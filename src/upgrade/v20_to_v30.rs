//! | Swagger 2.0 | OpenAPI 3.0 |
//! | --- | --- |
//! | `host`, `basePath`, `schemes` | `servers` |
//! | `definitions`, `parameters`, `responses`, `securityDefinitions` | `components`, with every `$ref` rewritten |
//! | `body` and `formData` parameters | `requestBody`, one entry per `consumes` media type |
//! | A response `schema` | `content`, one entry per `produces` media type |
//! | Inline type keywords of other parameters and headers | Their `schema` |
//! | `collectionFormat` | `style` and `explode` |
//! | `collectionFormat: tsv` | `x-collection-format: tsv`: 3.x has no tab style, but Honig still encodes it |
//! | `type: file` | `type: string` with `format: binary` |
//! | `x-nullable` | `nullable` |
//!
//! What is lost:
//!
//! - An unknown `collectionFormat` is decoded as `csv`.
//! - An unknown `OAuth2` `flow` is decoded as `implicit`.
//! - A security scheme of an unknown `type` is kept as written. Generated code does not use it.

use serde_json::{Value, json};

use crate::diag::Diagnostics;
use crate::json;
use crate::json::join;
use crate::json::{Category, Fields, Keyword, Member};
use crate::walk::Obj;

const DEFAULT_MEDIA: &str = "application/json";
use crate::json::Pointer;
use crate::spec::SWAGGER_METHODS as METHODS;
use crate::upgrade::Move;

pub(super) fn upgrade(doc: Value, diags: &mut Diagnostics) -> (Value, Vec<Move>) {
    let Value::Object(src) = doc else { return (doc, vec![]) };
    let mut cx = Cx { src: &src, diags, moves: vec![] };
    let mut out = Obj::new();
    out.insert(Member::OpenApi.as_str().into(), json!("3.0.3"));
    if let Some(v) = src.keyword(Member::Info) {
        out.insert(Member::Info.as_str().into(), v.clone());
    }
    if let Some(servers) = cx.servers() {
        out.insert(Member::Servers.as_str().into(), servers);
    }
    let global_consumes = media_list(src.keyword(Member::Consumes));
    let global_produces = media_list(src.keyword(Member::Produces));

    if let Some(Value::Object(paths)) = src.keyword(Member::Paths) {
        let mut new_paths = Obj::new();
        for (path, item) in paths {
            if path.starts_with("x-") {
                new_paths.insert(path.clone(), item.clone());
                continue;
            }
            let ptr = join(&Pointer::from_escaped("/paths"), path);
            new_paths.insert(path.clone(), cx.path_item(item, &ptr, &global_consumes, &global_produces));
        }
        out.insert(Member::Paths.as_str().into(), Value::Object(new_paths));
    }

    let comps = cx.components(&global_consumes, &global_produces);
    if !comps.is_empty() {
        out.insert(Member::Components.as_str().into(), Value::Object(comps));
    }
    for key in [Member::Security, Member::Tags, Member::ExternalDocs] {
        if let Some(v) = src.keyword(key) {
            out.insert(key.as_str().into(), v.clone());
        }
    }
    copy_extensions(&src, &mut out);

    let mut out = Value::Object(out);
    rewrite_refs(&mut out, &src);
    let moves = cx.moves;
    (out, moves)
}

/// A 2.0 parameter and where it is written.
type Written = (Pointer, Value);

struct Cx<'a> {
    src: &'a Obj,
    diags: &'a mut Diagnostics,
    /// The values that moved: where the 2.0 document has them and where the 3.0 document has them.
    moves: Vec<Move>,
}

impl Cx<'_> {
    /// Returns the 3.0 `components` of the 2.0 `definitions`, `responses`, `parameters` and `securityDefinitions`.
    fn components(&mut self, consumes: &[String], produces: &[String]) -> Obj {
        let mut comps = Obj::new();
        if let Some(Value::Object(defs)) = self.src.keyword(Member::Definitions) {
            let schemas: Obj = defs.iter().map(|(k, s)| (k.clone(), schema(s))).collect();
            self.moved_members(Member::Definitions, &[Member::Components, Member::Schemas], defs);
            comps.insert(Member::Schemas.as_str().into(), Value::Object(schemas));
        }
        if let Some(Value::Object(resps)) = self.src.keyword(Member::Responses) {
            let mut r = Obj::new();
            for (k, resp) in resps {
                let out = Self::response(resp, produces);
                let from = join(&Pointer::from_escaped("/responses"), k);
                self.response_moves(&from, &join(&Pointer::from_escaped("/components/responses"), k), resp, &out);
                r.insert(k.clone(), out);
            }
            comps.insert(Member::Responses.as_str().into(), Value::Object(r));
        }
        if let Some(Value::Object(params)) = self.src.keyword(Member::Parameters) {
            let mut ps = Obj::new();
            let mut bodies = Obj::new();
            for (k, p) in params {
                let from = join(&Pointer::from_escaped("/parameters"), k);
                match p.keyword(Member::In).and_then(Value::as_str) {
                    Some("body") => {
                        let body = body_request(p, consumes);
                        self.body_moves(&from, &join(&Pointer::from_escaped("/components/requestBodies"), k), &body);
                        bodies.insert(k.clone(), body);
                    }
                    // formData parameters cannot stand alone in 3.0; they are
                    // inlined into each operation's form body instead.
                    Some("formData") => {}
                    _ => {
                        let to = join(&Pointer::from_escaped("/components/parameters"), k);
                        self.moves.push((from.clone(), to.clone()));
                        self.moves.push((from, join(&to, Member::Schema.as_str())));
                        ps.insert(k.clone(), self.parameter(p, &to));
                    }
                }
            }
            if !ps.is_empty() {
                comps.insert(Member::Parameters.as_str().into(), Value::Object(ps));
            }
            if !bodies.is_empty() {
                comps.insert(Member::RequestBodies.as_str().into(), Value::Object(bodies));
            }
        }
        if let Some(Value::Object(defs)) = self.src.keyword(Member::SecurityDefinitions) {
            self.moved_members(Member::SecurityDefinitions, &[Member::Components, Member::SecuritySchemes], defs);
            let s: Obj = defs
                .iter()
                .map(|(k, d)| {
                    (k.clone(), self.security_scheme(d, &join(&Pointer::from_escaped("/securityDefinitions"), k)))
                })
                .collect();
            comps.insert(Member::SecuritySchemes.as_str().into(), Value::Object(s));
        }
        comps
    }

    /// Records that each member of `members`, under `from` in the 2.0 document, is under `to` in the 3.0 document.
    fn moved_members(&mut self, from: Member, to: &[Member], members: &Obj) {
        let from = join(&Pointer::root(), from.as_str());
        let to = to.iter().fold(Pointer::root(), |at, m| join(&at, m.as_str()));
        for k in members.keys() {
            self.moves.push((join(&from, k), join(&to, k)));
        }
    }

    /// Records where the 2.0 response `src` at `from` moved in the 3.0 response `out` at `to`: its `schema` into each
    /// media type of `content`, and each header into the `schema` of its 3.0 header.
    fn response_moves(&mut self, from: &Pointer, to: &Pointer, src: &Value, out: &Value) {
        self.moves.push((from.clone(), to.clone()));
        if src.keyword(Member::Schema).is_some() {
            for media in media_types(out) {
                let at = join(&join(to, Member::Content.as_str()), media);
                self.moves.push((join(from, Member::Schema.as_str()), join(&at, Member::Schema.as_str())));
            }
        }
        for name in src.keyword(Member::Headers).and_then(Value::as_object).into_iter().flat_map(Obj::keys) {
            let (from, to) =
                (join(&join(from, Member::Headers.as_str()), name), join(&join(to, Member::Headers.as_str()), name));
            self.moves.push((from, join(&to, Member::Schema.as_str())));
        }
    }

    /// Records where the 2.0 `body` parameter at `from` moved in the 3.0 request body `body` at `to`: its `schema`
    /// into each media type of `content`.
    fn body_moves(&mut self, from: &Pointer, to: &Pointer, body: &Value) {
        self.moves.push((from.clone(), to.clone()));
        for media in media_types(body) {
            let at = join(&join(to, Member::Content.as_str()), media);
            self.moves.push((join(from, Member::Schema.as_str()), join(&at, Member::Schema.as_str())));
        }
    }

    fn servers(&self) -> Option<Value> {
        let host = self.src.keyword(Member::Host).and_then(Value::as_str);
        let base = self.src.keyword(Member::BasePath).and_then(Value::as_str).unwrap_or("");
        if host.is_none() && base.is_empty() {
            return None;
        }
        let base = if base.is_empty() || base.starts_with('/') { base.to_owned() } else { format!("/{base}") };
        let Some(host) = host else {
            return Some(json!([{Member::Url.as_str(): base}]));
        };
        let schemes: Vec<&str> = self
            .src
            .keyword(Member::Schemes)
            .and_then(Value::as_array)
            .map(|s| json::strs(s).collect())
            .filter(|s: &Vec<&str>| !s.is_empty())
            .unwrap_or_else(|| vec!["https"]);
        Some(servers(schemes, host, &base))
    }

    fn path_item(&mut self, item: &Value, ptr: &Pointer, consumes: &[String], produces: &[String]) -> Value {
        let Value::Object(item) = item else { return item.clone() };
        let mut out = Obj::new();
        if let Some(r) = item.keyword(Member::Ref) {
            out.insert(Member::Ref.as_str().into(), r.clone());
        }
        // Path-level body/formData parameters must move into each operation.
        let (path_params, path_body_params) = self.split_params(item.keyword(Member::Parameters), ptr);
        if let Some(ps) = &path_params {
            let converted = self.parameters(ps, ptr);
            out.insert(Member::Parameters.as_str().into(), Value::Array(converted));
        }
        for m in METHODS {
            if let Some(op) = item.get(*m) {
                let op = self.operation(op, &join(ptr, m), &path_body_params, consumes, produces);
                out.insert((*m).into(), op);
            }
        }
        copy_extensions(item, &mut out);
        Value::Object(out)
    }

    /// Splits the parameter list of the path item or operation at `ptr` into (non-body params, body + formData
    /// params), each with where it is written. References to global body/formData parameters are resolved here.
    fn split_params(&self, params: Option<&Value>, ptr: &Pointer) -> (Option<Vec<Written>>, Vec<Written>) {
        let Some(Value::Array(ps)) = params else { return (None, vec![]) };
        let at = join(ptr, Member::Parameters.as_str());
        let mut plain = vec![];
        let mut body = vec![];
        for (i, p) in ps.iter().enumerate() {
            let written = (join(&at, &i.to_string()), p.clone());
            let resolved = self.resolve_param(p);
            match resolved.and_then(|r| r.keyword(Member::In)).and_then(Value::as_str) {
                Some("body" | "formData") => body.push(written),
                _ => plain.push(written),
            }
        }
        (Some(plain), body)
    }

    fn resolve_param<'b>(&'b self, p: &'b Value) -> Option<&'b Value> {
        match p.keyword(Member::Ref).and_then(Value::as_str) {
            Some(r) => self.src.keyword(Member::Parameters)?.get(parameter_key(r)?),
            None => Some(p),
        }
    }

    fn operation(
        &mut self,
        op: &Value,
        ptr: &Pointer,
        path_body: &[Written],
        consumes: &[String],
        produces: &[String],
    ) -> Value {
        let Value::Object(op) = op else { return op.clone() };
        let consumes = media_list(op.keyword(Member::Consumes)).or_default(consumes);
        let produces = media_list(op.keyword(Member::Produces)).or_default(produces);
        let mut out = Obj::new();
        for key in [Member::Tags, Member::Summary, Member::Description, Member::ExternalDocs, Member::OperationId] {
            if let Some(v) = op.keyword(key) {
                out.insert(key.as_str().into(), v.clone());
            }
        }

        let (params, mut body_params) = self.split_params(op.keyword(Member::Parameters), ptr);
        // Operation-level parameters override path-level ones with the same name+in.
        for pb in path_body {
            let name_in = |p: &Value| (p.keyword(Member::Name).cloned(), p.keyword(Member::In).cloned());
            let key = self.resolve_param(&pb.1).map(name_in);
            let overridden = body_params.iter().any(|(_, b)| self.resolve_param(b).map(name_in) == key);
            if !overridden {
                body_params.push(pb.clone());
            }
        }
        if let Some(ps) = params {
            let converted = self.parameters(&ps, ptr);
            if !converted.is_empty() {
                out.insert(Member::Parameters.as_str().into(), Value::Array(converted));
            }
        }
        let bodies: Vec<Value> = body_params.iter().map(|(_, p)| p.clone()).collect();
        if let Some(rb) = self.request_body(&bodies, &consumes) {
            self.request_body_moves(&body_params, &join(ptr, Member::RequestBody.as_str()), &rb);
            out.insert(Member::RequestBody.as_str().into(), rb);
        }
        if let Some(Value::Object(resps)) = op.keyword(Member::Responses) {
            let mut r = Obj::new();
            for (code, resp) in resps {
                if code.starts_with("x-") {
                    r.insert(code.clone(), resp.clone());
                } else {
                    let response = Self::response(resp, &produces);
                    let at = join(&join(ptr, Member::Responses.as_str()), code);
                    self.response_moves(&at, &at, resp, &response);
                    r.insert(code.clone(), response);
                }
            }
            out.insert(Member::Responses.as_str().into(), Value::Object(r));
        }
        for key in [Member::Deprecated, Member::Security] {
            if let Some(v) = op.keyword(key) {
                out.insert(key.as_str().into(), v.clone());
            }
        }
        if let Some(Value::Array(schemes)) = op.keyword(Member::Schemes)
            && let Some(host) = self.src.keyword(Member::Host).and_then(Value::as_str)
        {
            let base = self.src.keyword(Member::BasePath).and_then(Value::as_str).unwrap_or("");
            out.insert(Member::Servers.as_str().into(), servers(json::strs(schemes), host, base));
        }
        copy_extensions(op, &mut out);
        Value::Object(out)
    }

    fn request_body(&self, params: &[Value], consumes: &[String]) -> Option<Value> {
        let mut form = vec![];
        for p in params {
            let resolved = self.resolve_param(p)?.clone();
            match resolved.keyword(Member::In).and_then(Value::as_str) {
                Some("body") => {
                    // A $ref to a global body parameter maps to a requestBody ref.
                    if let Some(r) = p.keyword(Member::Ref).and_then(Value::as_str) {
                        let body = Pointer::component(Member::RequestBodies, &parameter_key(r)?);
                        return Some(json!({Member::Ref.as_str(): format!("#{body}")}));
                    }
                    let mut rb = body_request(&resolved, consumes);
                    if let Some(name) = resolved.keyword(Member::Name) {
                        rb["x-codegen-request-body-name"] = name.clone();
                    }
                    return Some(rb);
                }
                Some("formData") => form.push(resolved),
                _ => {}
            }
        }
        if form.is_empty() {
            return None;
        }
        let has_file = form.iter().any(|p| p.keyword(Keyword::Type).and_then(Value::as_str) == Some("file"));
        let mut props = Obj::new();
        let mut required = vec![];
        for p in &form {
            let name = p.keyword(Member::Name).and_then(Value::as_str).unwrap_or_default().to_owned();
            let mut s = Self::param_schema(p);
            if let Some(d) = p.keyword(Member::Description)
                && let Some(o) = s.as_object_mut()
            {
                o.insert(Keyword::Description.as_str().into(), d.clone());
            }
            props.insert(name.clone(), s);
            if p.keyword(Member::Required) == Some(&Value::Bool(true)) {
                required.push(json!(name));
            }
        }
        let mut schema = json!({Keyword::Type.as_str(): "object", Keyword::Properties.as_str(): props});
        if !required.is_empty() {
            schema[Keyword::Required.as_str()] = Value::Array(required);
        }
        let mut types: Vec<&str> = consumes.iter().map(String::as_str).filter(|c| is_form(c)).collect();
        if types.is_empty() || (has_file && !types.contains(&"multipart/form-data")) {
            types = vec![if has_file { "multipart/form-data" } else { "application/x-www-form-urlencoded" }];
        }
        // An array field keeps its `collectionFormat` in a urlencoded body. A multipart part has none.
        let encoding: Obj = form
            .iter()
            .filter_map(|p| Some((p.keyword(Member::Name)?.as_str()?.to_owned(), Self::form_encoding(p)?)))
            .collect();
        let content: Obj = types
            .iter()
            .map(|t| {
                let mut media = json!({Member::Schema.as_str(): schema.clone()});
                if *t == "application/x-www-form-urlencoded" && !encoding.is_empty() {
                    media[Member::Encoding.as_str()] = Value::Object(encoding.clone());
                }
                (t.to_string(), media)
            })
            .collect();
        let required_body = form.iter().any(|p| p.keyword(Member::Required) == Some(&Value::Bool(true)));
        let mut rb = json!({Member::Content.as_str(): content});
        if required_body {
            rb[Member::Required.as_str()] = json!(true);
        }
        Some(rb)
    }

    /// Records where the body or form parameters `params`, each with where it is written, moved in the request body
    /// `body` at `to`: a `body` parameter is the request body, each form parameter a property of its schema.
    fn request_body_moves(&mut self, params: &[Written], to: &Pointer, body: &Value) {
        for (from, p) in params {
            let resolved = self.resolve_param(p).cloned().unwrap_or_default();
            match resolved.keyword(Member::In).and_then(Value::as_str) {
                Some("body") => self.body_moves(from, to, body),
                Some("formData") => {
                    let name = resolved.keyword(Member::Name).and_then(Value::as_str).unwrap_or_default();
                    for media in media_types(body) {
                        let schema = join(&join(&join(to, Member::Content.as_str()), media), Member::Schema.as_str());
                        self.moves.push((from.clone(), join(&join(&schema, Keyword::Properties.as_str()), name)));
                    }
                }
                _ => {}
            }
        }
    }

    /// Each parameter of `ps`, with where it is written, at `ptr/parameters/<i>` in 3.0 form: its type moves into
    /// `schema`.
    fn parameters(&mut self, ps: &[Written], ptr: &Pointer) -> Vec<Value> {
        let ptr = join(ptr, Member::Parameters.as_str());
        let mut out = Vec::with_capacity(ps.len());
        for (i, (from, p)) in ps.iter().enumerate() {
            let to = join(&ptr, &i.to_string());
            self.moves.push((from.clone(), to.clone()));
            self.moves.push((from.clone(), join(&to, Member::Schema.as_str())));
            out.push(self.parameter(p, &to));
        }
        out
    }

    fn parameter(&mut self, p: &Value, ptr: &Pointer) -> Value {
        let Value::Object(p) = p else { return p.clone() };
        if let Some(r) = p.keyword(Member::Ref) {
            return json!({Member::Ref.as_str(): r});
        }
        let mut out = Obj::new();
        for key in [Member::Name, Member::In, Member::Description, Member::Required, Member::AllowEmptyValue] {
            if let Some(v) = p.keyword(key) {
                out.insert(key.as_str().into(), v.clone());
            }
        }
        let location = p.keyword(Member::In).and_then(Value::as_str).unwrap_or("query");
        if let Some((style, explode)) = self.collection_style(p, location, ptr) {
            out.insert(Member::Style.as_str().into(), json!(style));
            out.insert(Member::Explode.as_str().into(), json!(explode));
        }
        // No 3.x style is tab separated, and 3.x allows the delimited styles in a query only. Keep the format as an
        // extension: the generator decodes it back. Other tools see the 3.x default of the location.
        let format = p.keyword(Member::CollectionFormat).and_then(Value::as_str);
        let query_like = matches!(location, "query" | "formData");
        if p.keyword(Keyword::Type).and_then(Value::as_str) == Some("array")
            && (format == Some("tsv") || (!query_like && matches!(format, Some("ssv" | "pipes"))))
        {
            out.insert("x-collection-format".into(), json!(format));
        }
        out.insert(Member::Schema.as_str().into(), Self::param_schema(&Value::Object(p.clone())));
        copy_extensions(p, &mut out);
        Value::Object(out)
    }

    /// Maps `collectionFormat` to a 3.0 style. `None` means the 3.0 default is right.
    fn collection_style(&mut self, p: &Obj, location: &str, ptr: &Pointer) -> Option<(&'static str, bool)> {
        if p.keyword(Keyword::Type).and_then(Value::as_str) != Some("array") {
            return None;
        }
        let format = p.keyword(Member::CollectionFormat).and_then(Value::as_str).unwrap_or("csv");
        let query_like = matches!(location, "query" | "formData");
        match format {
            "csv" if query_like => Some(("form", false)),
            "csv" => None, // simple style, explode false: the 3.0 default for path/header
            "ssv" => query_like.then_some(("spaceDelimited", false)),
            "pipes" => query_like.then_some(("pipeDelimited", false)),
            "multi" => Some(("form", true)),
            "tsv" => query_like.then_some(("form", false)),
            other => {
                self.diags.warning(
                    join(ptr, Member::CollectionFormat.as_str()),
                    format!(
                        "collectionFormat `{other}` has no OpenAPI 3 equivalent: `csv` is used. Use `csv`, `ssv`, \
                         `tsv`, `pipes` or `multi`"
                    ),
                );
                query_like.then_some(("form", false))
            }
        }
    }

    /// Returns the `encoding` of a 2.0 form field of type array: its `collectionFormat` as a style, `csv` when it has
    /// none. `None` for a field of another type.
    fn form_encoding(p: &Value) -> Option<Value> {
        if p.keyword(Keyword::Type).and_then(Value::as_str) != Some("array") {
            return None;
        }
        let format = p.keyword(Member::CollectionFormat).and_then(Value::as_str).unwrap_or("csv");
        let (style, explode) = match format {
            "multi" => ("form", true),
            "ssv" => ("spaceDelimited", false),
            "pipes" => ("pipeDelimited", false),
            _ => ("form", false),
        };
        let mut encoding = json!({Member::Style.as_str(): style, Member::Explode.as_str(): explode});
        if format == "tsv" {
            encoding["x-collection-format"] = json!(format);
        }
        Some(encoding)
    }

    /// Builds a schema from a 2.0 parameter / header / items object.
    fn param_schema(p: &Value) -> Value {
        if let Some(s) = p.keyword(Member::Schema) {
            return schema(s);
        }
        let mut s = Obj::new();
        for key in Keyword::all(Category::Inline) {
            if let Some(v) = p.keyword(key) {
                let v = if key == Keyword::Items { Self::param_schema(v) } else { v.clone() };
                s.insert(key.as_str().into(), v);
            }
        }
        if s.keyword(Keyword::Type).and_then(Value::as_str) == Some("file") {
            s.insert(Keyword::Type.as_str().into(), json!("string"));
            s.insert(Keyword::Format.as_str().into(), json!("binary"));
        }
        if matches!(p.get("x-nullable"), Some(Value::Bool(true))) {
            s.insert(Keyword::Nullable.as_str().into(), json!(true));
        }
        Value::Object(s)
    }

    fn response(r: &Value, produces: &[String]) -> Value {
        let Value::Object(r) = r else { return r.clone() };
        if let Some(rf) = r.keyword(Member::Ref) {
            return json!({Member::Ref.as_str(): rf});
        }
        let mut out = Obj::new();
        let description = r.keyword(Member::Description).cloned().unwrap_or_else(|| json!(""));
        out.insert(Member::Description.as_str().into(), description);
        if let Some(Value::Object(headers)) = r.keyword(Member::Headers) {
            let h: Obj = headers
                .iter()
                .map(|(k, h)| {
                    let mut o = Obj::new();
                    if let Some(d) = h.keyword(Member::Description) {
                        o.insert(Member::Description.as_str().into(), d.clone());
                    }
                    o.insert(Member::Schema.as_str().into(), Self::param_schema(h));
                    (k.clone(), Value::Object(o))
                })
                .collect();
            out.insert(Member::Headers.as_str().into(), Value::Object(h));
        }
        let examples = r.keyword(Member::Examples).and_then(Value::as_object);
        if let Some(s) = r.keyword(Member::Schema) {
            let s = schema(s);
            let mut content = Obj::new();
            for mt in produces {
                let mut media = json!({Member::Schema.as_str(): s.clone()});
                if let Some(ex) = examples.and_then(|e| e.get(mt)) {
                    media[Member::Example.as_str()] = ex.clone();
                }
                content.insert(mt.clone(), media);
            }
            out.insert(Member::Content.as_str().into(), Value::Object(content));
        } else if let Some(ex) = examples {
            // Examples without a schema still describe the media types.
            let content: Obj = ex.iter().map(|(mt, v)| (mt.clone(), json!({Member::Example.as_str(): v}))).collect();
            out.insert(Member::Content.as_str().into(), Value::Object(content));
        }
        copy_extensions(r, &mut out);
        Value::Object(out)
    }

    fn security_scheme(&mut self, d: &Value, ptr: &Pointer) -> Value {
        let Value::Object(d) = d else { return d.clone() };
        let mut out = Obj::new();
        match d.keyword(Member::Type).and_then(Value::as_str) {
            Some("basic") => {
                out.insert(Member::Type.as_str().into(), json!("http"));
                out.insert(Member::Scheme.as_str().into(), json!("basic"));
            }
            Some("apiKey") => {
                out.insert(Member::Type.as_str().into(), json!("apiKey"));
                for key in [Member::Name, Member::In] {
                    if let Some(v) = d.keyword(key) {
                        out.insert(key.as_str().into(), v.clone());
                    }
                }
            }
            Some("oauth2") => {
                out.insert(Member::Type.as_str().into(), json!("oauth2"));
                let flow_name = match d.keyword(Member::Flow).and_then(Value::as_str) {
                    Some("implicit") => "implicit",
                    Some("password") => "password",
                    Some("application") => "clientCredentials",
                    Some("accessCode") => "authorizationCode",
                    other => {
                        self.diags.warning(
                            join(ptr, Member::Flow.as_str()),
                            format!(
                                "unknown OAuth2 flow {other:?}: `implicit` is used. Use `implicit`, `password`, \
                                 `application` or `accessCode`"
                            ),
                        );
                        "implicit"
                    }
                };
                let mut flow = Obj::new();
                for key in [Member::AuthorizationUrl, Member::TokenUrl] {
                    if let Some(v) = d.keyword(key) {
                        flow.insert(key.as_str().into(), v.clone());
                    }
                }
                flow.insert(
                    Member::Scopes.as_str().into(),
                    d.keyword(Member::Scopes).cloned().unwrap_or_else(|| json!({})),
                );
                out.insert(Member::Flows.as_str().into(), json!({ flow_name: flow }));
            }
            other => {
                self.diags.warning(
                    join(ptr, Member::Type.as_str()),
                    format!(
                        "unknown security scheme type {other:?}: it is kept as it is. Use `basic`, `apiKey` or `oauth2`"
                    ),
                );
                return Value::Object(d.clone());
            }
        }
        if let Some(desc) = d.keyword(Member::Description) {
            out.insert(Member::Description.as_str().into(), desc.clone());
        }
        copy_extensions(d, &mut out);
        Value::Object(out)
    }
}

/// Returns the key of the entry of the global `parameters` that the local reference `r` refers to.
fn parameter_key(r: &str) -> Option<String> {
    Pointer::from_escaped(r.strip_prefix('#')?).key_in(&join(&Pointer::root(), Member::Parameters.as_str()))
}

/// Returns a 2.0 body parameter as a 3.0 Request Body.
fn body_request(p: &Value, consumes: &[String]) -> Value {
    let s = p.keyword(Member::Schema).map_or_else(|| json!({}), schema);
    let mut types: Vec<&String> = consumes.iter().filter(|c| !is_form(c)).collect();
    let fallback = DEFAULT_MEDIA.to_owned();
    if types.is_empty() {
        types.push(&fallback);
    }
    let content: Obj = types.into_iter().map(|t| (t.clone(), json!({Member::Schema.as_str(): s.clone()}))).collect();
    let mut rb = json!({Member::Content.as_str(): content});
    if let Some(d) = p.keyword(Member::Description) {
        rb[Member::Description.as_str()] = d.clone();
    }
    if p.keyword(Member::Required) == Some(&Value::Bool(true)) {
        rb[Member::Required.as_str()] = json!(true);
    }
    if let (Value::Object(o), Some(out)) = (p, rb.as_object_mut()) {
        copy_extensions(o, out);
    }
    rb
}

fn is_form(media: &str) -> bool {
    media.starts_with("multipart/form-data") || media.starts_with("application/x-www-form-urlencoded")
}

/// Returns a 2.0 Schema Object as a 3.0 Schema Object (recursively).
fn schema(s: &Value) -> Value {
    match s {
        Value::Object(o) => {
            let mut out = Obj::new();
            for (k, v) in o {
                if k == "x-nullable" {
                    if v == &Value::Bool(true) {
                        out.insert(Keyword::Nullable.as_str().into(), json!(true));
                    }
                    continue;
                }
                let v = match Keyword::of(k) {
                    Some(Keyword::Properties | Keyword::Definitions) => match v.as_object() {
                        Some(m) => Value::Object(m.iter().map(|(k, s)| (k.clone(), schema(s))).collect()),
                        None => v.clone(),
                    },
                    Some(Keyword::Items | Keyword::AdditionalProperties | Keyword::Not) => schema(v),
                    Some(Keyword::AllOf | Keyword::AnyOf | Keyword::OneOf) => match v.as_array() {
                        Some(a) => Value::Array(a.iter().map(schema).collect()),
                        None => v.clone(),
                    },
                    Some(Keyword::Discriminator) => match v.as_str() {
                        Some(name) => json!({Member::PropertyName.as_str(): name}),
                        None => v.clone(),
                    },
                    Some(_) | None => v.clone(),
                };
                out.insert(k.clone(), v);
            }
            if out.keyword(Keyword::Type).and_then(Value::as_str) == Some("file") {
                out.insert(Keyword::Type.as_str().into(), json!("string"));
                out.insert(Keyword::Format.as_str().into(), json!("binary"));
            }
            Value::Object(out)
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => s.clone(),
    }
}

/// Returns the media types of the `content` of the 3.0 request body or response `v`.
fn media_types(v: &Value) -> impl Iterator<Item = &String> {
    v.keyword(Member::Content).and_then(Value::as_object).into_iter().flat_map(Obj::keys)
}

fn media_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| json::strings(a)).unwrap_or_default()
}

trait OrDefault {
    fn or_default(self, fallback: &[String]) -> Vec<String>;
}

impl OrDefault for Vec<String> {
    fn or_default(self, fallback: &[String]) -> Vec<String> {
        if !self.is_empty() {
            self
        } else if !fallback.is_empty() {
            fallback.to_vec()
        } else {
            vec![DEFAULT_MEDIA.to_owned()]
        }
    }
}

fn copy_extensions(from: &Obj, to: &mut Obj) {
    for (k, v) in from {
        if k.starts_with("x-") && k != "x-nullable" {
            to.insert(k.clone(), v.clone());
        }
    }
}

/// Rewrites every `$ref` to the 3.0 component locations. Works for local refs
/// and for the fragment part of external refs (`other.yaml#/definitions/A`). A name that 3.0 allows needs no
/// percent-encoding. One of 2.0 can: each reference to it gets the same text, so it stays one component.
fn rewrite_refs(v: &mut Value, src: &Obj) {
    json::each_object_mut(v, &Pointer::root(), "", &mut |o, _| {
        if let Some(Value::String(r)) = o.get_mut(Member::Ref.as_str()) {
            *r = rewrite_ref(r, src);
        }
    });
}

fn rewrite_ref(r: &str, src: &Obj) -> String {
    let Some((file, frag)) = r.split_once('#') else { return r.to_owned() };
    let frag = json::canonical(frag);
    let new_frag = if let Some(rest) = frag.strip_prefix("/definitions/") {
        format!("/components/schemas/{rest}")
    } else if let Some(rest) = frag.strip_prefix("/responses/") {
        format!("/components/responses/{rest}")
    } else if let Some(rest) = frag.strip_prefix("/parameters/") {
        // Only local refs can be classified; external ones are assumed non-body.
        let is_body = file.is_empty()
            && src
                .keyword(Member::Parameters)
                .and_then(|p| p.get(json::unescape_token(rest.split('/').next().unwrap_or(rest))))
                .and_then(|p| p.keyword(Member::In))
                .and_then(Value::as_str)
                == Some("body");
        if is_body { format!("/components/requestBodies/{rest}") } else { format!("/components/parameters/{rest}") }
    } else {
        frag
    };
    format!("{file}#{new_frag}")
}

/// Returns a server per scheme at `host` and `base`.
fn servers<'s>(schemes: impl IntoIterator<Item = &'s str>, host: &str, base: &str) -> Value {
    Value::Array(schemes.into_iter().map(|s| json!({Member::Url.as_str(): format!("{s}://{host}{base}")})).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(doc: Value) -> Value {
        upgrade(doc, &mut Diagnostics::default()).0
    }

    /// A shared body parameter becomes a request body and a shared form field none: 3.0 has neither as a parameter.
    #[test]
    fn a_shared_body_or_form_field_is_no_shared_parameter() {
        let out = up(json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": {},
            "parameters": {
                "order": {"name": "order", "in": "body", "schema": {"type": "object"}},
                "note": {"name": "note", "in": "formData", "type": "string"}
            }
        }));
        let comps = &out["components"];
        assert_eq!(comps["requestBodies"]["order"]["content"]["application/json"]["schema"], json!({"type": "object"}));
        assert_eq!(comps.get("parameters"), None, "{comps:#}");
    }

    /// A host without a base path is a server.
    #[test]
    fn a_host_alone_is_a_server() {
        let out = up(
            json!({"swagger": "2.0", "info": {"title": "t", "version": "1"}, "host": "shop.example.com", "paths": {}}),
        );
        assert!(out["servers"][0]["url"].as_str().is_some_and(|u| u.ends_with("//shop.example.com")), "{out:#}");
    }

    /// A form field of the operation replaces the one of its path with the same name. The others of the path stay.
    #[test]
    fn a_form_field_of_the_operation_replaces_the_one_of_its_path() {
        let out = up(json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"},
            "paths": {"/orders": {
                "parameters": [{"name": "sku", "in": "formData", "type": "string"}, {"name": "note", "in": "formData", "type": "string"}],
                "post": {"consumes": ["application/x-www-form-urlencoded"],
                    "parameters": [{"name": "sku", "in": "formData", "type": "integer"}],
                    "responses": {"200": {"description": "ok"}}}
            }}
        }));
        let media = &out["paths"]["/orders"]["post"]["requestBody"]["content"]["application/x-www-form-urlencoded"];
        let props = &media["schema"]["properties"];
        assert_eq!((&props["sku"]["type"], &props["note"]["type"]), (&json!("integer"), &json!("string")), "{media:#}");
        assert_eq!(media.get("encoding"), None, "no field needs an encoding: {media:#}");
    }

    /// Only an array keeps a collection format that 3.x cannot write; a query takes the delimited ones.
    #[test]
    fn only_a_format_without_a_style_is_kept() {
        let out = up(json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"},
            "paths": {"/orders": {"get": {"parameters": [
                {"name": "skus", "in": "query", "type": "array", "items": {"type": "string"}, "collectionFormat": "csv"},
                {"name": "tags", "in": "query", "type": "array", "items": {"type": "string"}, "collectionFormat": "pipes"}
            ], "responses": {"200": {"description": "ok"}}}}}
        }));
        for p in out["paths"]["/orders"]["get"]["parameters"].as_array().unwrap() {
            assert_eq!(p.get("x-collection-format"), None, "{p:#}");
        }
    }

    /// The schemas inside a schema are upgraded too.
    #[test]
    fn nested_schemas_are_upgraded() {
        let file = json!({"type": "file"});
        let out = up(json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": {},
            "definitions": {"Upload": {"type": "object",
                "properties": {"scan": file}, "items": file, "allOf": [file]}}
        }));
        let upload = &out["components"]["schemas"]["Upload"];
        let binary = json!({"type": "string", "format": "binary"});
        assert_eq!((&upload["properties"]["scan"], &upload["items"], &upload["allOf"][0]), (&binary, &binary, &binary));
    }

    /// A parameter keeps its `x-` extensions. `x-nullable` moves into its schema as `nullable`.
    #[test]
    fn a_parameter_keeps_its_extensions_but_x_nullable() {
        let out = up(json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {"parameters": [
                {"name": "q", "in": "query", "type": "string", "x-nullable": true, "x-note": "n"}
            ], "responses": {"200": {"description": "ok"}}}}}
        }));
        let p = &out["paths"]["/a"]["get"]["parameters"][0];
        assert_eq!((p.get("x-note"), p.get("x-nullable")), (Some(&json!("n")), None), "{p:#}");
        assert_eq!(p["schema"]["nullable"], json!(true), "{p:#}");
    }

    /// A description may have properties called `default`, `enum` and `example`. They contain schemas whose references
    /// move too.
    #[test]
    fn a_property_named_like_a_keyword_has_its_reference_rewritten() {
        let out = up(json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": {},
            "definitions": {
                "JSON": {"description": "any JSON value"},
                "Props": {"type": "object", "properties": {
                    "default": {"$ref": "#/definitions/JSON"},
                    "enum": {"type": "array", "items": {"$ref": "#/definitions/JSON"}},
                    "example": {"$ref": "#/definitions/JSON"}
                }}
            }
        }));
        let props = &out["components"]["schemas"]["Props"]["properties"];
        assert_eq!(props["default"]["$ref"], "#/components/schemas/JSON");
        assert_eq!(props["enum"]["items"]["$ref"], "#/components/schemas/JSON");
        assert_eq!(props["example"]["$ref"], "#/components/schemas/JSON");
    }

    /// A form with a file travels as `multipart/form-data`. Another form type beside it in `consumes` stays.
    #[test]
    fn a_form_with_a_file_is_multipart() {
        let (url, multi) = ("application/x-www-form-urlencoded", "multipart/form-data");
        for (consumes, want) in [(vec![url], vec![multi]), (vec![multi, url], vec![multi, url])] {
            let out = up(json!({
                "swagger": "2.0", "info": {"title": "t", "version": "1"},
                "paths": {"/a": {"post": {"consumes": consumes, "parameters": [{"name": "f", "in": "formData", "type": "file"}],
                    "responses": {"200": {"description": "ok"}}}}}
            }));
            let content = out["paths"]["/a"]["post"]["requestBody"]["content"].as_object().unwrap();
            assert_eq!(content.keys().collect::<Vec<_>>(), want, "{consumes:?}");
        }
    }

    /// A form array keeps its `collectionFormat` on the wire: `csv` is `ids=1,2`, not `ids=1&ids=2`.
    #[test]
    fn a_form_array_keeps_its_collection_format() {
        let cases = [
            (None, json!({"style": "form", "explode": false})),
            (Some("csv"), json!({"style": "form", "explode": false})),
            (Some("multi"), json!({"style": "form", "explode": true})),
            (Some("ssv"), json!({"style": "spaceDelimited", "explode": false})),
            (Some("pipes"), json!({"style": "pipeDelimited", "explode": false})),
            (Some("tsv"), json!({"style": "form", "explode": false, "x-collection-format": "tsv"})),
        ];
        for (format, want) in cases {
            let mut ids = json!({"name": "ids", "in": "formData", "type": "array", "items": {"type": "integer"}});
            if let Some(f) = format {
                ids["collectionFormat"] = json!(f);
            }
            let out = up(json!({
                "swagger": "2.0", "info": {"title": "t", "version": "1"},
                "paths": {"/a": {"post": {"consumes": ["application/x-www-form-urlencoded"],
                    "parameters": [ids, {"name": "n", "in": "formData", "type": "string"}],
                    "responses": {"200": {"description": "ok"}}}}}
            }));
            let encoding =
                &out["paths"]["/a"]["post"]["requestBody"]["content"]["application/x-www-form-urlencoded"]["encoding"];
            assert_eq!(encoding, &json!({"ids": want}), "{format:?}");
        }
    }

    #[test]
    fn host_and_base_path_become_servers() {
        let out = up(json!({"swagger": "2.0", "host": "api.x.com", "basePath": "/v1", "schemes": ["https", "http"]}));
        assert_eq!(out["servers"], json!([{"url": "https://api.x.com/v1"}, {"url": "http://api.x.com/v1"}]));
    }

    #[test]
    fn body_param_becomes_request_body() {
        let out = up(json!({
            "swagger": "2.0", "consumes": ["application/json", "application/xml"],
            "paths": {"/products": {"post": {
                "parameters": [{"in": "body", "name": "product", "required": true, "schema": {"$ref": "#/definitions/Product"}}],
                "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Product"}}}
            }}},
            "definitions": {"Product": {"type": "object", "discriminator": "kind", "x-nullable": true}}
        }));
        let op = &out["paths"]["/products"]["post"];
        assert_eq!(op["requestBody"]["required"], true);
        assert_eq!(op["requestBody"]["content"]["application/xml"]["schema"]["$ref"], "#/components/schemas/Product");
        assert_eq!(
            op["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/Product"
        );
        assert!(op.get("parameters").is_none());
        let product = &out["components"]["schemas"]["Product"];
        assert_eq!(product["discriminator"], json!({"propertyName": "kind"}));
        assert_eq!(product["nullable"], true);
    }

    #[test]
    fn form_data_becomes_multipart_with_file() {
        let out = up(json!({"swagger": "2.0", "paths": {"/up": {"post": {
            "parameters": [
                {"in": "formData", "name": "file", "type": "file", "required": true},
                {"in": "formData", "name": "note", "type": "string"}
            ],
            "responses": {"204": {"description": "ok"}}
        }}}}));
        let schema = &out["paths"]["/up"]["post"]["requestBody"]["content"]["multipart/form-data"]["schema"];
        assert_eq!(schema["properties"]["file"], json!({"type": "string", "format": "binary"}));
        assert_eq!(schema["required"], json!(["file"]));
    }

    #[test]
    fn collection_formats_map_to_styles() {
        let out = up(json!({"swagger": "2.0", "paths": {"/a": {"get": {
            "parameters": [
                {"in": "query", "name": "csv", "type": "array", "items": {"type": "string"}},
                {"in": "query", "name": "multi", "type": "array", "collectionFormat": "multi", "items": {"type": "integer"}},
                {"in": "query", "name": "pipes", "type": "array", "collectionFormat": "pipes", "items": {"type": "string"}},
                {"in": "header", "name": "h", "type": "array", "items": {"type": "string"}}
            ],
            "responses": {"200": {"description": "ok"}}
        }}}}));
        let ps = &out["paths"]["/a"]["get"]["parameters"];
        assert_eq!((ps[0]["style"].clone(), ps[0]["explode"].clone()), (json!("form"), json!(false)));
        assert_eq!((ps[1]["style"].clone(), ps[1]["explode"].clone()), (json!("form"), json!(true)));
        assert_eq!(ps[2]["style"], "pipeDelimited");
        assert!(ps[3].get("style").is_none());
        assert_eq!(ps[1]["schema"], json!({"type": "array", "items": {"type": "integer"}}));
    }

    #[test]
    fn global_params_and_refs_are_relocated() {
        let out = up(json!({
            "swagger": "2.0",
            "parameters": {
                "Limit": {"in": "query", "name": "limit", "type": "integer"},
                "Body": {"in": "body", "name": "b", "schema": {"type": "object"}}
            },
            "paths": {"/a": {"post": {
                "parameters": [{"$ref": "#/parameters/Limit"}, {"$ref": "#/parameters/Body"}],
                "responses": {"200": {"$ref": "#/responses/Ok"}}
            }}},
            "responses": {"Ok": {"description": "ok"}}
        }));
        let op = &out["paths"]["/a"]["post"];
        assert_eq!(op["parameters"], json!([{"$ref": "#/components/parameters/Limit"}]));
        assert_eq!(op["requestBody"], json!({"$ref": "#/components/requestBodies/Body"}));
        assert_eq!(op["responses"]["200"], json!({"$ref": "#/components/responses/Ok"}));
        assert_eq!(out["components"]["parameters"]["Limit"]["schema"], json!({"type": "integer"}));
    }

    #[test]
    fn oauth_flows_are_renamed() {
        let out = up(json!({"swagger": "2.0", "securityDefinitions": {
            "o": {"type": "oauth2", "flow": "accessCode", "authorizationUrl": "a", "tokenUrl": "t", "scopes": {"r": "read"}},
            "b": {"type": "basic"}
        }}));
        let s = &out["components"]["securitySchemes"];
        assert_eq!(s["o"]["flows"]["authorizationCode"]["tokenUrl"], "t");
        assert_eq!(s["b"], json!({"type": "http", "scheme": "basic"}));
    }

    /// A pointer into a schema of a response, a response header, a body or a form field of the 3.0 document leads back
    /// to where the 2.0 document writes it.
    #[test]
    fn a_pointer_into_a_moved_schema_leads_back_to_the_2_0_document() {
        let ok = json!({"204": {"description": "ok"}});
        let (_, moves) = upgrade(
            json!({
                "swagger": "2.0", "info": {"title": "shop", "version": "1"}, "consumes": ["application/json"],
                "produces": ["application/json"],
                "paths": {
                    "/products": {"get": {"responses": {"200": {
                        "description": "the products",
                        "schema": {"type": "object", "properties": {"sku": {"type": "string"}}},
                        "headers": {"X-Total": {"type": "integer"}}
                    }}}},
                    "/orders": {"post": {"parameters": [
                        {"name": "order", "in": "body", "schema": {"type": "object", "properties": {"sku": {"type": "string"}}}}
                    ], "responses": ok}},
                    "/notes": {"post": {"consumes": ["application/x-www-form-urlencoded"], "parameters": [
                        {"name": "note", "in": "formData", "type": "string"}
                    ], "responses": ok}}
                }
            }),
            &mut Diagnostics::default(),
        );
        let written = |at: &str| {
            crate::upgrade::written(&Pointer::from_escaped(at), std::slice::from_ref(&moves))
                .map(|p| p.as_str().to_owned())
        };
        for (upgraded, original) in [
            (
                "/paths/~1products/get/responses/200/content/application~1json/schema/properties/sku",
                "/paths/~1products/get/responses/200/schema/properties/sku",
            ),
            (
                "/paths/~1products/get/responses/200/headers/X-Total/schema",
                "/paths/~1products/get/responses/200/headers/X-Total",
            ),
            (
                "/paths/~1orders/post/requestBody/content/application~1json/schema/properties/sku",
                "/paths/~1orders/post/parameters/0/schema/properties/sku",
            ),
            (
                "/paths/~1notes/post/requestBody/content/application~1x-www-form-urlencoded/schema/properties/note",
                "/paths/~1notes/post/parameters/0",
            ),
        ] {
            assert_eq!(written(upgraded).as_deref(), Some(original), "{upgraded}");
        }
    }
}
