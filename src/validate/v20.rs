//! Swagger 2.0 validation on the document as written.
//!
//! There is no typed 2.0 model: generation upgrades to 3.2 first. Each rule is
//! a MUST or a **Required** field of the 2.0 specification; pointers point
//! into the original document.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::diag::Diagnostics;
use crate::json;
use crate::json::{Fields, Keyword, Member, each_object, join, pointer};

use crate::json::Pointer;
use crate::spec::SWAGGER_METHODS as METHODS;
const SCHEMES: &[&str] = &["http", "https", "ws", "wss"];
const LOCATIONS: &[&str] = &["query", "header", "path", "formData", "body"];
const PARAM_TYPES: &[&str] = &["string", "number", "integer", "boolean", "array", "file"];
const ITEM_TYPES: &[&str] = &["string", "number", "integer", "boolean", "array"];
const COLLECTION_FORMATS: &[&str] = &["csv", "ssv", "tsv", "pipes", "multi"];

/// Fixed fields per object for "unknown field" errors (`x-` is always allowed). A path item also has its methods.
const ROOT: &[Member] = &[
    Member::Swagger,
    Member::Info,
    Member::Host,
    Member::BasePath,
    Member::Schemes,
    Member::Consumes,
    Member::Produces,
    Member::Paths,
    Member::Definitions,
    Member::Parameters,
    Member::Responses,
    Member::SecurityDefinitions,
    Member::Security,
    Member::Tags,
    Member::ExternalDocs,
];
const INFO: &[Member] =
    &[Member::Title, Member::Description, Member::TermsOfService, Member::Contact, Member::License, Member::Version];
const PATH_ITEM: &[Member] = &[Member::Ref, Member::Parameters];
const OPERATION: &[Member] = &[
    Member::Tags,
    Member::Summary,
    Member::Description,
    Member::ExternalDocs,
    Member::OperationId,
    Member::Consumes,
    Member::Produces,
    Member::Parameters,
    Member::Responses,
    Member::Schemes,
    Member::Deprecated,
    Member::Security,
];
const RESPONSE: &[Member] = &[Member::Description, Member::Schema, Member::Headers, Member::Examples];

/// Validates a Swagger 2.0 document.
pub(crate) fn validate(doc: &Value, diags: &mut Diagnostics) {
    let mut v = V { root: doc, diags, operation_ids: BTreeMap::new() };
    v.run();
}

struct V<'a> {
    root: &'a Value,
    diags: &'a mut Diagnostics,
    operation_ids: BTreeMap<String, Pointer>,
}

impl V<'_> {
    fn run(&mut self) {
        let Some(root) = self.root.as_object() else { return };
        self.fields(root, &Pointer::root(), ROOT, &[]);
        match root.keyword(Member::Info) {
            Some(Value::Object(info)) => {
                self.fields(info, &Pointer::from_escaped("/info"), INFO, &[]);
                for k in [Member::Title, Member::Version] {
                    self.required_str(info, &Pointer::from_escaped("/info"), k);
                }
                if let Some(Value::Object(l)) = info.keyword(Member::License) {
                    self.required_str(l, &Pointer::from_escaped("/info/license"), Member::Name);
                }
            }
            _ => self.diags.error(Pointer::root(), "`info` is required"),
        }
        if let Some(host) = root.keyword(Member::Host).and_then(Value::as_str)
            && (host.contains("://") || host.contains('/'))
        {
            self.diags.error(
                Pointer::from_escaped("/host"),
                format!("`host` must be the host only, without scheme or path: `{host}`"),
            );
        }
        if let Some(base) = root.keyword(Member::BasePath).and_then(Value::as_str)
            && !base.starts_with('/')
        {
            self.diags.error(Pointer::from_escaped("/basePath"), "`basePath` must start with `/`");
        }
        self.schemes(root.keyword(Member::Schemes), &Pointer::from_escaped("/schemes"));
        self.security_definitions(root.keyword(Member::SecurityDefinitions));
        self.security(root.keyword(Member::Security), &Pointer::from_escaped("/security"));
        self.tags(root.keyword(Member::Tags));
        let consumes = root.keyword(Member::Consumes);
        match root.keyword(Member::Paths) {
            Some(Value::Object(paths)) => {
                for (path, item) in paths {
                    if path.starts_with("x-") {
                        continue;
                    }
                    let ptr = join(&Pointer::from_escaped("/paths"), path);
                    if !path.starts_with('/') {
                        self.diags.error(&ptr, "a path must start with `/`");
                    }
                    if let Some(message) = super::path_template::path_character(path) {
                        self.diags.error(&ptr, message);
                    }
                    self.path_item(path, item, &ptr, consumes);
                }
            }
            _ => self.diags.error(Pointer::root(), "`paths` is required"),
        }
        for (name, p) in json::members(self.root, Member::Parameters) {
            self.parameter(p, &join(&Pointer::from_escaped("/parameters"), name));
        }
        for (name, r) in json::members(self.root, Member::Responses) {
            self.response(r, &join(&Pointer::from_escaped("/responses"), name));
        }
        for (name, s) in json::members(self.root, Member::Definitions) {
            self.schema(s, &join(&Pointer::from_escaped("/definitions"), name));
        }
        self.refs();
    }

    /// Checks for unknown fixed fields: 2.0 allows only its own and `x-` ones.
    fn fields(&mut self, o: &Map<String, Value>, ptr: &Pointer, known: &[Member], methods: &[&str]) {
        let known = |k: &str| methods.contains(&k) || Member::of(k).is_some_and(|m| known.contains(&m));
        for k in o.keys().filter(|k| !k.starts_with("x-") && !known(k)) {
            self.diags.error(join(ptr, k), format!("unknown field `{k}`"));
        }
    }

    fn required_str(&mut self, o: &Map<String, Value>, ptr: &Pointer, key: Member) {
        if !o.keyword(key).is_some_and(Value::is_string) {
            self.diags.error(ptr, format!("`{}` is required", key.as_str()));
        }
    }

    fn schemes(&mut self, v: Option<&Value>, ptr: &Pointer) {
        for (i, s) in json::items(v) {
            if !s.as_str().is_some_and(|s| SCHEMES.contains(&s)) {
                self.diags.error(join(ptr, &i.to_string()), format!("scheme {s} must be one of http, https, ws, wss"));
            }
        }
    }

    fn security_definitions(&mut self, v: Option<&Value>) {
        let Some(Value::Object(defs)) = v else { return };
        for (name, d) in defs {
            let ptr = join(&Pointer::from_escaped("/securityDefinitions"), name);
            let Some(d) = d.as_object() else { continue };
            let s = |k: Member| d.keyword(k).and_then(Value::as_str);
            match s(Member::Type) {
                Some("basic") => {}
                Some("apiKey") => {
                    if s(Member::Name).is_none() {
                        self.diags.error(&ptr, "an `apiKey` scheme needs `name`");
                    }
                    if !matches!(s(Member::In), Some("query" | "header")) {
                        self.diags.error(
                            join(&ptr, Member::In.as_str()),
                            "an `apiKey` scheme needs `in`: `query` or `header`",
                        );
                    }
                }
                Some("oauth2") => {
                    let flow = s(Member::Flow);
                    if !matches!(flow, Some("implicit" | "password" | "application" | "accessCode")) {
                        self.diags.error(
                            join(&ptr, Member::Flow.as_str()),
                            "an `oauth2` scheme needs `flow`: `implicit`, `password`, `application` or `accessCode`",
                        );
                    }
                    if matches!(flow, Some("implicit" | "accessCode")) && s(Member::AuthorizationUrl).is_none() {
                        self.diags.error(&ptr, "this flow needs `authorizationUrl`");
                    }
                    if matches!(flow, Some("password" | "application" | "accessCode")) && s(Member::TokenUrl).is_none()
                    {
                        self.diags.error(&ptr, "this flow needs `tokenUrl`");
                    }
                    if !d.keyword(Member::Scopes).is_some_and(Value::is_object) {
                        self.diags.error(&ptr, "an `oauth2` scheme needs `scopes`");
                    }
                }
                _ => {
                    self.diags.error(join(&ptr, Member::Type.as_str()), "`type` must be `basic`, `apiKey` or `oauth2`");
                }
            }
        }
    }

    /// Checks that each name is a declared scheme and that only `oauth2` ones list scopes.
    fn security(&mut self, v: Option<&Value>, ptr: &Pointer) {
        let defs = self.root.keyword(Member::SecurityDefinitions).and_then(Value::as_object);
        for (i, req) in json::items(v) {
            for (name, scopes) in req.as_object().into_iter().flatten() {
                let at = join(ptr, &i.to_string());
                match defs.and_then(|d| d.get(name)) {
                    None => self.diags.error(at, format!("security scheme `{name}` is not defined")),
                    Some(d) => {
                        let oauth = d.keyword(Member::Type).and_then(Value::as_str) == Some("oauth2");
                        if !oauth && scopes.as_array().is_some_and(|s| !s.is_empty()) {
                            self.diags.error(
                                join(&at, name),
                                format!("`{name}` is not `oauth2`: its scope list must be empty"),
                            );
                        }
                    }
                }
            }
        }
    }

    fn tags(&mut self, v: Option<&Value>) {
        let mut seen = BTreeSet::new();
        for (i, t) in json::items(v) {
            match t.keyword(Member::Name).and_then(Value::as_str) {
                Some(n) if !seen.insert(n) => self
                    .diags
                    .error(join(&Pointer::from_escaped("/tags"), &i.to_string()), format!("duplicate tag `{n}`")),
                Some(_) => {}
                None => self.diags.error(join(&Pointer::from_escaped("/tags"), &i.to_string()), "`name` is required"),
            }
        }
    }

    fn path_item(&mut self, path: &str, item: &Value, ptr: &Pointer, consumes: Option<&Value>) {
        let Some(item) = item.as_object() else { return };
        self.fields(item, ptr, PATH_ITEM, METHODS);
        let shared = self.params_of(item.keyword(Member::Parameters), &join(ptr, Member::Parameters.as_str()));
        for m in METHODS {
            let Some(Value::Object(op)) = item.get(*m) else { continue };
            let optr = join(ptr, m);
            self.fields(op, &optr, OPERATION, &[]);
            if let Some(id) = op.keyword(Member::OperationId).and_then(Value::as_str)
                && let Some(prev) = self.operation_ids.insert(id.to_owned(), optr.clone())
            {
                self.diags.error(join(&optr, Member::OperationId.as_str()), super::v32::shared_operation_id(id, &prev));
            }
            self.schemes(op.keyword(Member::Schemes), &join(&optr, Member::Schemes.as_str()));
            self.security(op.keyword(Member::Security), &join(&optr, Member::Security.as_str()));
            match op.keyword(Member::Responses) {
                Some(Value::Object(rs)) if rs.keys().any(|k| !k.starts_with("x-")) => {
                    for (code, r) in rs.iter().filter(|(k, _)| !k.starts_with("x-")) {
                        let rptr = join(&join(&optr, Member::Responses.as_str()), code);
                        if code != Member::Default.as_str()
                            && !(code.len() == crate::validate::STATUS_DIGITS
                                && code.bytes().all(|b| b.is_ascii_digit()))
                        {
                            self.diags.error(&rptr, format!("`{code}` is not a status code or `default`"));
                        }
                        self.response(r, &rptr);
                    }
                }
                _ => self.diags.error(&optr, "`responses` needs at least one response"),
            }
            let own = self.params_of(op.keyword(Member::Parameters), &join(&optr, Member::Parameters.as_str()));
            // Operation parameters override path-level ones (name + in).
            let mut all: Vec<(Map<String, Value>, Pointer)> = own.clone();
            for (p, pptr) in &shared {
                let key = |p: &Map<String, Value>| (p.keyword(Member::Name).cloned(), p.keyword(Member::In).cloned());
                if !own.iter().any(|(o, _)| key(o) == key(p)) {
                    all.push((p.clone(), pptr.clone()));
                }
            }
            self.operation_params(path, &all, &own, &optr, op.keyword(Member::Consumes).or(consumes));
        }
    }

    /// Parameters of a list with `$ref`s resolved. Each is validated on its own.
    fn params_of(&mut self, v: Option<&Value>, ptr: &Pointer) -> Vec<(Map<String, Value>, Pointer)> {
        let mut out = vec![];
        for (i, p) in json::items(v) {
            let pptr = join(ptr, &i.to_string());
            let resolved = match p.keyword(Member::Ref).and_then(Value::as_str) {
                Some(r) => {
                    r.strip_prefix('#').and_then(|frag| pointer(self.root, &Pointer::from_escaped(frag))).cloned()
                }
                None => {
                    self.parameter(p, &pptr);
                    Some(p.clone())
                }
            };
            if let Some(Value::Object(o)) = resolved {
                out.push((o, pptr));
            }
        }
        out
    }

    /// Checks the rules across one operation's parameters (own and inherited).
    fn operation_params(
        &mut self,
        path: &str,
        all: &[(Map<String, Value>, Pointer)],
        own: &[(Map<String, Value>, Pointer)],
        optr: &Pointer,
        consumes: Option<&Value>,
    ) {
        let s = |p: &Map<String, Value>, k: Member| json::string(p, k);
        let mut seen = BTreeSet::new();
        for (p, pptr) in own {
            if !seen.insert((s(p, Member::Name), s(p, Member::In))) {
                self.diags.error(pptr, "duplicate parameter (same `name` and `in`)");
            }
        }
        let bodies = all.iter().filter(|(p, _)| s(p, Member::In).as_deref() == Some("body")).count();
        if bodies > 1 {
            self.diags.error(optr, "an operation has at most one `body` parameter");
        }
        let form = all.iter().any(|(p, _)| s(p, Member::In).as_deref() == Some("formData"));
        if bodies > 0 && form {
            self.diags.error(optr, "`body` and `formData` parameters cannot be combined");
        }
        let vars: BTreeSet<&str> = path.split('{').skip(1).filter_map(|r| r.split_once('}')).map(|(v, _)| v).collect();
        let path_params: BTreeSet<String> = all
            .iter()
            .filter(|(p, _)| s(p, Member::In).as_deref() == Some("path"))
            .filter_map(|(p, _)| s(p, Member::Name))
            .collect();
        for (p, pptr) in all {
            if s(p, Member::In).as_deref() == Some("path")
                && let Some(n) = s(p, Member::Name)
                && !vars.contains(n.as_str())
            {
                self.diags.error(pptr, format!("path parameter `{n}` does not appear in the path"));
            }
        }
        for v in vars.iter().filter(|v| !path_params.contains(**v)) {
            self.diags.error(optr, format!("path variable `{v}` has no `in: path` parameter"));
        }
        // A `file` parameter needs a form media type to travel in.
        let file = all.iter().any(|(p, _)| json::string(p, Keyword::Type).as_deref() == Some("file"));
        let form_media = consumes.and_then(Value::as_array).is_some_and(|c| {
            json::strs(c).any(|m| {
                let m = m.split(';').next().unwrap_or("").trim();
                m == "multipart/form-data" || m == "application/x-www-form-urlencoded"
            })
        });
        if file && !form_media {
            self.diags.error(
                optr,
                "a `type: file` parameter needs `consumes` with `multipart/form-data` or `application/x-www-form-urlencoded`",
            );
        }
    }

    fn parameter(&mut self, p: &Value, ptr: &Pointer) {
        let Some(p) = p.as_object() else { return };
        let s = |k: Member| p.keyword(k).and_then(Value::as_str);
        if s(Member::Name).is_none() {
            self.diags.error(ptr, "`name` is required");
        }
        let Some(at) = s(Member::In).filter(|i| LOCATIONS.contains(i)) else {
            self.diags
                .error(join(ptr, Member::In.as_str()), "`in` must be `query`, `header`, `path`, `formData` or `body`");
            return;
        };
        if at == "path" && p.keyword(Member::Required) != Some(&Value::Bool(true)) {
            self.diags.error(join(ptr, Member::Required.as_str()), "path parameters must have `required: true`");
        }
        if at == "body" {
            match p.keyword(Member::Schema) {
                Some(schema) => self.schema(schema, &join(ptr, Member::Schema.as_str())),
                None => self.diags.error(ptr, "a `body` parameter needs `schema`"),
            }
            return;
        }
        match p.keyword(Keyword::Type).and_then(Value::as_str) {
            Some(t) if PARAM_TYPES.contains(&t) => {
                if t == "file" && at != "formData" {
                    self.diags
                        .error(join(ptr, Keyword::Type.as_str()), "`type: file` is only for `formData` parameters");
                }
                if t == "array" {
                    self.items(p.keyword(Keyword::Items), &join(ptr, Keyword::Items.as_str()));
                }
            }
            _ => self.diags.error(
                join(ptr, Keyword::Type.as_str()),
                "`type` must be `string`, `number`, `integer`, `boolean`, `array` or `file`",
            ),
        }
        if let Some(cf) = s(Member::CollectionFormat) {
            if !COLLECTION_FORMATS.contains(&cf) {
                self.diags
                    .error(join(ptr, Member::CollectionFormat.as_str()), format!("unknown collectionFormat `{cf}`"));
            } else if cf == "multi" && !matches!(at, "query" | "formData") {
                self.diags
                    .error(join(ptr, Member::CollectionFormat.as_str()), "`multi` is only for `query` and `formData`");
            }
        }
        if p.has(Member::AllowEmptyValue) && !matches!(at, "query" | "formData") {
            self.diags.error(
                join(ptr, Member::AllowEmptyValue.as_str()),
                "`allowEmptyValue` is only for `query` and `formData`",
            );
        }
    }

    /// Checks an Items Object (and Header Object): a simple type or `array` with `items`.
    fn items(&mut self, v: Option<&Value>, ptr: &Pointer) {
        let Some(Value::Object(i)) = v else {
            self.diags.error(ptr, "`type: array` needs `items`");
            return;
        };
        match i.keyword(Keyword::Type).and_then(Value::as_str) {
            Some("array") => self.items(i.keyword(Keyword::Items), &join(ptr, Keyword::Items.as_str())),
            Some(t) if ITEM_TYPES.contains(&t) => {}
            _ => self.diags.error(
                join(ptr, Keyword::Type.as_str()),
                "`type` must be `string`, `number`, `integer`, `boolean` or `array`",
            ),
        }
    }

    fn response(&mut self, r: &Value, ptr: &Pointer) {
        let Some(r) = r.as_object() else { return };
        if r.has(Member::Ref) {
            return;
        }
        self.fields(r, ptr, RESPONSE, &[]);
        if !r.keyword(Member::Description).is_some_and(Value::is_string) {
            self.diags.error(ptr, "`description` is required");
        }
        if let Some(schema) = r.keyword(Member::Schema) {
            self.schema(schema, &join(ptr, Member::Schema.as_str()));
        }
        for (name, h) in r.keyword(Member::Headers).and_then(Value::as_object).into_iter().flatten() {
            self.items(Some(h), &join(&join(ptr, Member::Headers.as_str()), name));
        }
    }

    /// Checks the 2.0 `discriminator`. It is a property of this schema and required.
    fn schema(&mut self, s: &Value, ptr: &Pointer) {
        let Some(o) = s.as_object() else { return };
        if let Some(d) = o.keyword(Keyword::Discriminator).and_then(Value::as_str) {
            let declared = json::object(o, Keyword::Properties).is_some_and(|p| p.contains_key(d));
            let required = o
                .keyword(Keyword::Required)
                .and_then(Value::as_array)
                .is_some_and(|r| r.iter().any(|x| x.as_str() == Some(d)));
            // A MUST. But the official 2.0 schema cannot check it and many documents break it (mostly not in
            // `required`).
            if !declared || !required {
                self.diags.warning(
                    join(ptr, Keyword::Discriminator.as_str()),
                    format!(
                        "discriminator `{d}` must be a property of this schema and in `required`. Add `{d}` to \
                         `properties` and `required`"
                    ),
                );
            }
        }
    }

    /// Checks that every local `$ref` resolves.
    fn refs(&mut self) {
        let (root, diags) = (self.root, &mut *self.diags);
        each_object(root, &Pointer::root(), "", &mut |o, ptr| {
            if let Some(r) = o.keyword(Keyword::Ref).and_then(Value::as_str)
                && let Some(frag) = r.strip_prefix('#')
                && pointer(root, &Pointer::from_escaped(frag)).is_none()
            {
                diags.error(join(ptr, Keyword::Ref.as_str()), format!("`{r}` does not resolve"));
            }
        });
    }
}
