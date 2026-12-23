//! The 3.2 rules beyond what parsing covers. They run on the typed model that every 3.x document is upgraded to.
//!
//! Driven by the official OAI test suite (`tests/fixtures/oai-v32/fail`).
//! Every rule records a diagnostic and continues.

use std::collections::{BTreeMap, BTreeSet};

use honig::__private::is_digits;
use honig::http::Method;
use serde_json::Value;

use super::schema_rules::PatternFault;
use crate::diag::Diagnostics;
use crate::json::Doc;
use crate::json::join;
use crate::json::{Fields, Keyword, Member};
use crate::version::Version;

use crate::json::Pointer;
use crate::spec::METHODS;
use crate::spec::{
    Callback, Components, Encoding, Entries, Example, Extra, Header, Link, Map, MediaType, OpenApi, Operation,
    Parameter, ParameterLocation, ParameterStyle, PathItem, RefOr, RequestBody, Response, Schema, SecurityRequirement,
    SecurityScheme, SecuritySchemeType, Server, from_value_as,
};

/// Checks the rules parsing cannot cover in a document written as `version` and upgraded to 3.2, and records every
/// violation. The `openapi` field of an older document is checked by [`super::newer_fields`] on the original instead.
pub(crate) fn validate_as(doc: &OpenApi, resolved: &Doc, version: Version, diags: &mut Diagnostics) {
    let mut v =
        V { diags, resolved, op_ids: BTreeMap::new(), links: vec![], version, seen: BTreeSet::new(), referred: vec![] };
    v.root(doc);
    super::overlap::check(resolved, diags);
    for (ptr, message) in super::schema_rules::errors(&resolved.root) {
        diags.error(&ptr, message);
    }
    let without_unicode = matches!(version, Version::V20 | Version::V30);
    for (ptr, (message, fault)) in super::schema_rules::pattern_faults(&resolved.root) {
        match fault {
            PatternFault::NeedlessEscape if without_unicode => {}
            PatternFault::OtherMeaning if without_unicode => diags.warning(
                &ptr,
                format!(
                    "{message}. It is read without, as ECMA-262 5.1, which OAS 2.0 and 3.0 ask for. Write the pattern \
                     without it, or declare OpenAPI 3.1"
                ),
            ),
            PatternFault::Invalid | PatternFault::NeedlessEscape | PatternFault::OtherMeaning => {
                diags.error(&ptr, message);
            }
        }
    }
}

/// Returns the error for an `operationId` that the operation at `prev` uses too, with the two ways to rename one.
pub(super) fn shared_operation_id(id: &str, prev: &Pointer) -> String {
    format!(
        "operationId `{id}` is also used at {prev}: rename one of the two, in the description or with an overlay action \
         that updates its `operationId`"
    )
}

struct V<'a> {
    diags: &'a mut Diagnostics,
    resolved: &'a Doc,
    op_ids: BTreeMap<String, Pointer>,
    /// Link `operationId`s with their pointers. They are checked once every operation is known.
    links: Vec<(String, Pointer)>,
    /// Version the document was written in.
    version: Version,
    /// The path items and callbacks (`true`) checked so far: a `$ref` may lead to one twice.
    seen: BTreeSet<(Pointer, bool)>,
    /// The path items and callbacks (`true`) that a local `$ref` refers to. They are checked after those of `paths`,
    /// `webhooks` and `components`, wherever they are.
    referred: Vec<(Pointer, bool)>,
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

fn is_component_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
}

impl V<'_> {
    fn unknown(&mut self, extra: &Extra, ptr: &Pointer) {
        for k in extra.keys() {
            if !k.starts_with("x-") {
                self.diags.error(join(ptr, k), format!("unknown field `{k}`"));
            }
        }
    }

    fn root(&mut self, d: &OpenApi) {
        let ok_version = d.openapi.strip_prefix("3.2.").and_then(|rest| rest.split('-').next()).is_some_and(is_digits);
        if !ok_version && self.version == Version::V32 {
            self.diags
                .error(Pointer::from_escaped("/openapi"), format!("`{}` is not a valid 3.2.x version", d.openapi));
        }
        if d.paths.is_none() && d.components.is_none() && d.webhooks.is_none() {
            self.diags.error(Pointer::root(), "a document needs at least one of `paths`, `components` or `webhooks`");
        }
        self.unknown(&d.extra, &Pointer::root());
        self.unknown(&d.info.extra, &Pointer::from_escaped("/info"));
        if let Some(l) = &d.info.license {
            self.unknown(&l.extra, &Pointer::from_escaped("/info/license"));
            if l.identifier.is_some() && l.url.is_some() {
                self.diags
                    .error(Pointer::from_escaped("/info/license"), "`identifier` and `url` are mutually exclusive");
            }
        }
        if let Some(c) = &d.info.contact {
            self.unknown(&c.extra, &Pointer::from_escaped("/info/contact"));
        }
        self.servers(d.servers.as_deref(), &Pointer::from_escaped("/servers"));
        let mut tag_names = BTreeSet::new();
        for (i, t) in indexed(d.tags.as_deref()) {
            let ptr = join(&Pointer::from_escaped("/tags"), &i.to_string());
            self.unknown(&t.extra, &ptr);
            if !tag_names.insert(t.name.as_str()) {
                self.diags.error(join(&ptr, Member::Name.as_str()), format!("duplicate tag `{}`", t.name));
            }
        }
        // Tag `parent` is 3.2; older documents get one `newer_fields` error instead.
        for (i, t) in indexed(d.tags.as_deref()).filter(|_| self.version == Version::V32) {
            if let Some(p) = &t.parent
                && !tag_names.contains(p.as_str())
            {
                self.diags.error(
                    join(&join(&Pointer::from_escaped("/tags"), &i.to_string()), Member::Parent.as_str()),
                    format!("parent tag `{p}` is not defined"),
                );
            }
        }
        let schemes: BTreeSet<String> =
            d.components.iter().flat_map(|c| c.security_schemes.iter().flatten()).map(|(k, _)| k.clone()).collect();
        self.security(d.security.as_deref(), &schemes, &Pointer::from_escaped("/security"));
        if let Some(paths) = &d.paths {
            for (path, item) in paths.iter() {
                let ptr = join(&Pointer::from_escaped("/paths"), path);
                if !path.starts_with('/') {
                    self.diags.error(&ptr, "path must start with `/`");
                }
                if let Some(message) = super::path_template::path_character(path) {
                    self.diags.error(&ptr, message);
                }
                self.path_item(item, &ptr, Some(path), &schemes);
            }
        }
        for (k, item) in d.webhooks.iter().flatten() {
            self.path_item(item, &join(&Pointer::from_escaped("/webhooks"), k), None, &schemes);
        }
        if let Some(c) = &d.components {
            self.components(c, &schemes);
        }
        self.referred_items(&schemes);
        for (id, ptr) in std::mem::take(&mut self.links) {
            if !self.op_ids.contains_key(&id) {
                // Warning: the description may span documents this file does not include.
                self.diags.warning(
                    join(&ptr, Member::OperationId.as_str()),
                    format!("no operation has operationId `{id}`. Fix the `operationId` of the link"),
                );
            }
        }
        if self.version == Version::V32 {
            self.tag_cycles(d);
        }
        if let Some(paths) = &d.paths {
            self.path_shapes(paths);
        }
    }

    /// Checks that `parent` chains do not loop.
    fn tag_cycles(&mut self, d: &OpenApi) {
        let parents: BTreeMap<&str, &str> =
            d.tags.iter().flatten().filter_map(|t| t.parent.as_deref().map(|p| (t.name.as_str(), p))).collect();
        for (i, t) in indexed(d.tags.as_deref()) {
            let mut cur = t.name.as_str();
            for _ in 0..=parents.len() {
                match parents.get(cur) {
                    Some(&p) if p == t.name => {
                        self.diags.error(
                            join(&join(&Pointer::from_escaped("/tags"), &i.to_string()), Member::Parent.as_str()),
                            format!("tag `{}` is its own ancestor", t.name),
                        );
                        break;
                    }
                    Some(&p) => cur = p,
                    None => break,
                }
            }
        }
    }

    /// Checks paths: two that differ only in variable names are the same path, and a variable
    /// must not appear twice in one template. The 2.0 text allows two such paths: there they are the same path when both
    /// have the same method, which no request could tell apart.
    fn path_shapes(&mut self, paths: &Entries<PathItem>) {
        let mut shapes: BTreeMap<(String, Option<&str>), &str> = BTreeMap::new();
        for (path, item) in paths.iter() {
            let mut shape = String::new();
            let mut vars = BTreeSet::new();
            let mut rest = path.as_str();
            while let Some((before, after)) = rest.split_once('{') {
                shape.push_str(before);
                shape.push_str("{}");
                let Some((var, tail)) = after.split_once('}') else { break };
                if !vars.insert(var) {
                    self.diags.error(
                        join(&Pointer::from_escaped("/paths"), path),
                        format!("path variable `{var}` appears twice"),
                    );
                }
                rest = tail;
            }
            shape.push_str(rest);
            let methods: Vec<Option<&str>> = if self.version == Version::V20 {
                item.operations().into_iter().map(|(method, _)| Some(method)).collect()
            } else {
                vec![None]
            };
            let mut same = None;
            for method in methods {
                same = shapes.insert((shape.clone(), method), path).or(same);
            }
            if let Some(other) = same {
                self.diags.error(
                    join(&Pointer::from_escaped("/paths"), path),
                    format!("`{path}` and `{other}` are the same templated path"),
                );
            }
        }
    }

    fn servers(&mut self, servers: Option<&[Server]>, ptr: &Pointer) {
        for (i, s) in indexed(servers) {
            let ptr = join(ptr, &i.to_string());
            self.unknown(&s.extra, &ptr);
            // The variables' braces are not part of the URL syntax.
            let mut url = s.url.clone();
            let mut seen = BTreeSet::new();
            while let Some((before, after)) = url.clone().split_once('{') {
                let Some((var, tail)) = after.split_once('}') else { break };
                if !seen.insert(var.to_owned()) {
                    self.diags
                        .error(join(&ptr, Member::Url.as_str()), format!("server variable `{var}` appears twice"));
                }
                url = format!("{before}x{tail}");
            }
            if url.contains('?') || url.contains('#') {
                self.diags.error(join(&ptr, Member::Url.as_str()), "a server URL must not have a query or a fragment");
            }
            for (name, var) in s.variables.iter().flatten() {
                let vptr = join(&join(&ptr, Member::Variables.as_str()), name);
                self.unknown(&var.extra, &vptr);
                if let Some(values) = &var.enum_values {
                    if values.is_empty() {
                        self.diags.error(join(&vptr, Keyword::Enum.as_str()), "`enum` must not be empty");
                    } else if !values.contains(&var.default) {
                        let at = join(&vptr, Member::Default.as_str());
                        if self.version == Version::V30 {
                            self.diags.warning(at, "`default` should be one of the `enum` values. OAS 3.1 requires it");
                        } else {
                            self.diags.error(at, "`default` must be one of the `enum` values");
                        }
                    }
                }
            }
        }
    }

    fn security(&mut self, reqs: Option<&[SecurityRequirement]>, schemes: &BTreeSet<String>, ptr: &Pointer) {
        for (i, req) in indexed(reqs) {
            for name in req.keys() {
                // URI references (3.2) that resolve were renamed to component
                // names while bundling. One left points at a document that is
                // not available. It is valid but unchecked. So it is only a warning
                // (generating a server refuses it).
                if schemes.contains(name) {
                } else if name.contains('#') {
                    self.diags.warning(
                        join(ptr, &i.to_string()),
                        format!(
                            "security scheme `{name}` does not resolve: a generated server would refuse to build. \
                             Define it in `components/securitySchemes`"
                        ),
                    );
                } else {
                    self.diags.error(join(ptr, &i.to_string()), format!("security scheme `{name}` is not defined"));
                }
            }
        }
    }

    fn components(&mut self, c: &Components, schemes: &BTreeSet<String>) {
        let base = &Pointer::from_escaped("/components");
        self.unknown(&c.extra, base);
        macro_rules! names {
            ($field:ident, $key:expr) => {
                for (name, _) in c.$field.iter().flatten() {
                    // The 2.0 text has no rule for these names.
                    if self.version != Version::V20 && !is_component_name(name) {
                        self.diags.error(
                            join(&join(base, $key.as_str()), name),
                            "component names may only use `A-Za-z0-9.-_`",
                        );
                    }
                }
            };
        }
        names!(schemas, Member::Schemas);
        names!(responses, Member::Responses);
        names!(parameters, Member::Parameters);
        names!(examples, Member::Examples);
        names!(request_bodies, Member::RequestBodies);
        names!(headers, Member::Headers);
        names!(security_schemes, Member::SecuritySchemes);
        names!(links, Member::Links);
        names!(callbacks, Member::Callbacks);
        names!(path_items, Member::PathItems);
        names!(media_types, Member::MediaTypes);
        for (k, s) in c.schemas.iter().flatten() {
            self.schema(s, &join(&Pointer::from_escaped("/components/schemas"), k));
        }
        for (k, r) in c.responses.iter().flatten() {
            self.ref_or(r, &join(&Pointer::from_escaped("/components/responses"), k), Self::response);
        }
        for (k, p) in c.parameters.iter().flatten() {
            self.ref_or(p, &join(&Pointer::from_escaped("/components/parameters"), k), Self::parameter);
        }
        for (k, e) in c.examples.iter().flatten() {
            self.ref_or(e, &join(&Pointer::from_escaped("/components/examples"), k), Self::example);
        }
        for (k, b) in c.request_bodies.iter().flatten() {
            self.ref_or(b, &join(&Pointer::from_escaped("/components/requestBodies"), k), Self::request_body);
        }
        for (k, h) in c.headers.iter().flatten() {
            self.ref_or(h, &join(&Pointer::from_escaped("/components/headers"), k), Self::header);
        }
        for (k, m) in c.media_types.iter().flatten() {
            self.ref_or(m, &join(&Pointer::from_escaped("/components/mediaTypes"), k), Self::media_type);
        }
        for (k, l) in c.links.iter().flatten() {
            self.ref_or(l, &join(&Pointer::from_escaped("/components/links"), k), Self::link);
        }
        for (k, s) in c.security_schemes.iter().flatten() {
            self.ref_or(s, &join(&Pointer::from_escaped("/components/securitySchemes"), k), Self::security_scheme);
        }
        for (k, cb) in c.callbacks.iter().flatten() {
            self.callback(cb, &join(&Pointer::from_escaped("/components/callbacks"), k), schemes);
        }
        for (k, item) in c.path_items.iter().flatten() {
            self.path_item(item, &join(&Pointer::from_escaped("/components/pathItems"), k), None, schemes);
        }
    }

    fn check_ref(&mut self, r: Option<&str>, ptr: &Pointer) {
        if let Some(r) = r
            && r.starts_with('#')
            && self.resolved.get(r).is_none()
        {
            self.diags.error(join(ptr, Member::Ref.as_str()), format!("`{r}` does not resolve"));
        }
    }

    fn ref_or<T>(&mut self, r: &RefOr<T>, ptr: &Pointer, f: impl FnOnce(&mut Self, &T, &Pointer)) {
        match r {
            RefOr::Ref(reference) => {
                self.check_ref(Some(&reference.reference), ptr);
                // Reference Objects allow only $ref, summary and description.
                // The spec says that other siblings "SHALL be ignored".
                for k in reference.extra.keys().filter(|k| !k.starts_with("x-")) {
                    self.diags.warning(
                        join(ptr, k),
                        format!("`{k}` next to `$ref` is ignored. Move it into the referenced object"),
                    );
                }
            }
            RefOr::Item(t) => f(self, t, ptr),
        }
    }

    /// Checks each path item and callback that a local `$ref` refers to, and what those refer to in turn.
    fn referred_items(&mut self, schemes: &BTreeSet<String>) {
        while let Some((ptr, is_callback)) = self.referred.pop() {
            let Some(target) = crate::json::pointer(&self.resolved.root, &ptr).cloned() else { continue };
            if is_callback {
                if let Ok(callback) = from_value_as(target) {
                    self.callback(&callback, &ptr, schemes);
                }
            } else if let Ok(item) = from_value_as(target) {
                self.path_item(&item, &ptr, None, schemes);
            }
        }
    }

    /// Queues what the local `$ref` `r` refers to, a callback or else a path item, for its own check.
    fn refer(&mut self, r: &str, is_callback: bool) {
        self.referred.extend(self.resolved.local_pointer(r).map(|ptr| (ptr, is_callback)));
    }

    fn callback(&mut self, cb: &RefOr<Callback>, ptr: &Pointer, schemes: &BTreeSet<String>) {
        if !self.seen.insert((ptr.clone(), true)) {
            return;
        }
        match cb {
            RefOr::Item(cb) => {
                for (expr, item) in cb.iter() {
                    self.path_item(item, &join(ptr, expr), None, schemes);
                }
            }
            RefOr::Ref(r) => {
                self.check_ref(Some(&r.reference), ptr);
                self.refer(&r.reference, true);
            }
        }
    }

    fn path_item(&mut self, item: &PathItem, ptr: &Pointer, template: Option<&str>, schemes: &BTreeSet<String>) {
        if !self.seen.insert((ptr.clone(), false)) {
            return;
        }
        self.unknown(&item.extra, ptr);
        self.check_ref(item.reference.as_deref(), ptr);
        if let Some(r) = &item.reference {
            self.refer(r, false);
        }
        self.servers(item.servers.as_deref(), &join(ptr, Member::Servers.as_str()));
        for (k, _) in item.additional_operations.iter().flatten() {
            let at = join(&join(ptr, Member::AdditionalOperations.as_str()), k);
            if METHODS.contains(&k.to_ascii_lowercase().as_str()) {
                self.diags.error(at, format!("`{k}` must use the fixed `{}` field", k.to_ascii_lowercase()));
            } else if Method::from_bytes(k.as_bytes()).is_err() {
                self.diags.error(
                    at,
                    format!(
                        "`{k}` is no HTTP method: a request sends it as its method, a token (RFC 9110 section 9.1)"
                    ),
                );
            }
        }
        let shared = item.parameters.as_deref().unwrap_or_default();
        self.params(shared, &join(ptr, Member::Parameters.as_str()));
        self.querystring_rules(shared, &[], &join(ptr, Member::Parameters.as_str()));
        for (method, op) in item.operations() {
            let optr = if METHODS.contains(&method.to_ascii_lowercase().as_str()) {
                join(ptr, &method.to_ascii_lowercase())
            } else {
                join(&join(ptr, Member::AdditionalOperations.as_str()), method)
            };
            self.operation(op, &optr, shared, template, schemes);
        }
    }

    fn operation(
        &mut self,
        op: &Operation<PathItem>,
        ptr: &Pointer,
        shared: &[RefOr<Parameter>],
        template: Option<&str>,
        schemes: &BTreeSet<String>,
    ) {
        self.unknown(&op.extra, ptr);
        if let Some(id) = &op.operation_id
            && let Some(prev) = self.op_ids.insert(id.clone(), ptr.clone())
        {
            self.diags.error(join(ptr, Member::OperationId.as_str()), shared_operation_id(id, &prev));
        }
        let own = op.parameters.as_deref().unwrap_or_default();
        self.params(own, &join(ptr, Member::Parameters.as_str()));
        self.querystring_rules(shared, own, &join(ptr, Member::Parameters.as_str()));
        if let Some(t) = template {
            self.path_params(t, shared, own, ptr);
        }
        if let Some(b) = &op.request_body {
            self.ref_or(b, &join(ptr, Member::RequestBody.as_str()), Self::request_body);
        }
        for (code, r) in op.responses.iter().flat_map(Entries::iter) {
            let rptr = join(&join(ptr, Member::Responses.as_str()), code);
            let valid = code == Member::Default.as_str() || {
                let b = code.as_bytes();
                b.len() == crate::validate::STATUS_DIGITS
                    && b[0].is_ascii_digit()
                    && (b[1..].iter().all(u8::is_ascii_digit) || &b[1..] == b"XX")
            };
            if !valid {
                self.diags.error(&rptr, format!("`{code}` is not a status code, range (`2XX`) or `default`"));
            }
            self.ref_or(r, &rptr, Self::response);
        }
        self.security(op.security.as_deref(), schemes, &join(ptr, Member::Security.as_str()));
        self.servers(op.servers.as_deref(), &join(ptr, Member::Servers.as_str()));
        for (k, cb) in op.callbacks.iter().flatten() {
            self.callback(cb, &join(&join(ptr, Member::Callbacks.as_str()), k), schemes);
        }
    }

    fn resolve_param<'p>(&'p self, p: &'p RefOr<Parameter>) -> Option<Parameter> {
        match p {
            RefOr::Item(p) => Some(p.clone()),
            RefOr::Ref(r) => self.resolved.get(&r.reference).and_then(|v| from_value_as(v.clone()).ok()),
        }
    }

    fn params(&mut self, ps: &[RefOr<Parameter>], ptr: &Pointer) {
        let mut seen = BTreeSet::new();
        for (i, p) in ps.iter().enumerate() {
            let pptr = join(ptr, &i.to_string());
            self.ref_or(p, &pptr, Self::parameter);
            if let Some(p) = self.resolve_param(p) {
                // Names are case sensitive (3.2 4.12.1) except a header's (RFC 9110).
                let name =
                    if p.location == ParameterLocation::Header { p.name.to_ascii_lowercase() } else { p.name.clone() };
                let key = (name, p.location);
                if !seen.insert(key) {
                    self.diags.error(&pptr, format!("duplicate parameter `{}` in {:?}", p.name, p.location));
                }
            }
        }
    }

    fn querystring_rules(&mut self, shared: &[RefOr<Parameter>], own: &[RefOr<Parameter>], ptr: &Pointer) {
        // An operation's own parameter overrides a shared one with the same name+in.
        let own_ps: Vec<Parameter> = own.iter().filter_map(|p| self.resolve_param(p)).collect();
        let mut all: Vec<Parameter> = shared
            .iter()
            .filter_map(|p| self.resolve_param(p))
            .filter(|s| !own_ps.iter().any(|o| o.name == s.name && o.location == s.location))
            .collect();
        all.extend(own_ps);
        let qs = all.iter().filter(|p| p.location == ParameterLocation::Querystring).count();
        let q = all.iter().filter(|p| p.location == ParameterLocation::Query).count();
        if qs > 1 {
            self.diags.error(ptr, "at most one `querystring` parameter is allowed");
        }
        if qs > 0 && q > 0 {
            self.diags.error(ptr, "`querystring` and `query` parameters cannot be combined");
        }
    }

    fn path_params(&mut self, template: &str, shared: &[RefOr<Parameter>], own: &[RefOr<Parameter>], ptr: &Pointer) {
        let names: Vec<&str> = template.split('{').skip(1).filter_map(|s| s.split_once('}').map(|(n, _)| n)).collect();
        let declared: Vec<Parameter> = shared
            .iter()
            .chain(own)
            .filter_map(|p| self.resolve_param(p))
            .filter(|p| p.location == ParameterLocation::Path)
            .collect();
        for n in &names {
            if !declared.iter().any(|p| p.name == *n) {
                self.diags.error(ptr, format!("path parameter `{n}` is not declared"));
            }
        }
        for p in &declared {
            if !names.contains(&p.name.as_str()) {
                self.diags.error(ptr, format!("path parameter `{}` does not appear in the path", p.name));
            }
        }
    }

    /// Returns whether the `type` of a schema allows an array or an object. Local `$ref`s are followed.
    fn is_composite(&self, s: &Schema) -> bool {
        let Ok(mut v) = serde_json::to_value(s) else { return false };
        // Every link of the chain once: a `$ref` met again is a cycle, which has no `type` to find.
        let mut seen = BTreeSet::new();
        while let Some(r) = v.keyword(Member::Ref).and_then(Value::as_str).map(str::to_owned) {
            match self.resolved.get(&r).filter(|_| seen.insert(r.clone())) {
                Some(target) => v = target.clone(),
                None => break,
            }
        }
        let composite = |t: &Value| matches!(t.as_str(), Some("array" | "object"));
        match v.keyword(Member::Type) {
            Some(Value::Array(ts)) => ts.iter().any(composite),
            Some(t) => composite(t),
            None => false,
        }
    }

    /// 3.2 section 4.12.5 Style Values: "Combinations not represented in this table are not permitted."
    fn parameter_style(&mut self, p: &Parameter, ptr: &Pointer) {
        if let Some(style) = p.style {
            use ParameterLocation as L;
            use ParameterStyle as S;
            let allowed: &[ParameterLocation] = match style {
                S::Matrix | S::Label => &[L::Path],
                S::Simple => &[L::Path, L::Header],
                S::Form => &[L::Query, L::Cookie],
                S::SpaceDelimited | S::PipeDelimited | S::DeepObject => &[L::Query],
                S::Cookie => &[L::Cookie],
            };
            if !allowed.contains(&p.location) {
                self.diags.error(
                    join(ptr, Member::Style.as_str()),
                    format!(
                        "style {} is not allowed for `in: {}` parameters",
                        serde_json::to_string(&style).unwrap_or_default(),
                        serde_json::to_string(&p.location).unwrap_or_default().trim_matches('"'),
                    ),
                );
            }
        }
    }

    fn parameter(&mut self, p: &Parameter, ptr: &Pointer) {
        self.unknown(&p.extra, ptr);
        self.parameter_style(p, ptr);
        match p.location {
            ParameterLocation::Path => {
                // A spec MUST. But the official schema (and many real specs) tolerate it.
                if p.required != Some(true) {
                    self.diags.warning(
                        join(ptr, Member::Required.as_str()),
                        "a path parameter is always required. Add `required: true`",
                    );
                }
                if p.name.contains(['{', '}']) {
                    self.diags
                        .error(join(ptr, Member::Name.as_str()), "path parameter names cannot contain `{` or `}`");
                }
            }
            ParameterLocation::Header => {
                if !is_token(&p.name) {
                    self.diags
                        .error(join(ptr, Member::Name.as_str()), format!("`{}` is not a valid header name", p.name));
                }
                if p.allow_reserved.is_some() {
                    self.diags.error(
                        join(ptr, Member::AllowReserved.as_str()),
                        "`allowReserved` is not allowed for header parameters",
                    );
                }
            }
            ParameterLocation::Cookie => {
                if p.style == Some(ParameterStyle::Cookie) && p.allow_reserved.is_some() {
                    self.diags.error(
                        join(ptr, Member::AllowReserved.as_str()),
                        "`allowReserved` is not allowed with `style: cookie`",
                    );
                }
                // 3.2.1 section 4.12.5.3: "The Cookie header prohibits unencoded commas,
                // therefore `explode: false` is invalid with `in: cookie`". An
                // array or object would join its items with commas. 3.2.0 and
                // earlier allowed it. So a document written for them only gets a warning.
                if p.explode == Some(false) && p.schema.as_ref().is_some_and(|s| self.is_composite(s)) {
                    let msg = "`explode: false` joins items with commas, which the Cookie header forbids. Set \
                               `explode: true`";
                    if self.version == Version::V32 {
                        self.diags.error(join(ptr, Member::Explode.as_str()), msg);
                    } else {
                        self.diags.warning(join(ptr, Member::Explode.as_str()), msg);
                    }
                }
            }
            ParameterLocation::Querystring => {
                if p.schema.is_some() || p.content.is_none() {
                    self.diags.error(ptr, "`querystring` parameters must use `content`, not `schema`");
                }
            }
            ParameterLocation::Query => {}
        }
        match (&p.schema, &p.content) {
            (Some(_), Some(_)) => self.diags.error(ptr, "`schema` and `content` are mutually exclusive"),
            (None, None) => self.diags.error(ptr, "a parameter needs `schema` or `content`"),
            (None, Some(c)) => {
                if c.len() != 1 {
                    self.diags.error(join(ptr, Member::Content.as_str()), "`content` must have exactly one entry");
                }
                if p.style.is_some() || p.explode.is_some() || p.allow_reserved.is_some() {
                    self.diags.error(ptr, "`style`, `explode` and `allowReserved` cannot be used with `content`");
                }
            }
            _ => {}
        }
        if let Some(s) = &p.schema {
            self.schema(s, &join(ptr, Member::Schema.as_str()));
        }
        self.examples(p.example.as_ref(), p.examples.as_ref(), ptr);
        self.content(p.content.as_ref(), ptr);
    }

    fn header(&mut self, h: &Header<MediaType>, ptr: &Pointer) {
        self.unknown(&h.extra, ptr);
        if h.style.is_some_and(|s| s != ParameterStyle::Simple) {
            self.diags.error(join(ptr, Member::Style.as_str()), "header `style` must be `simple`");
        }
        if h.schema.is_some() && h.content.is_some() {
            self.diags.error(ptr, "`schema` and `content` are mutually exclusive");
        }
        if let Some(s) = &h.schema {
            self.schema(s, &join(ptr, Member::Schema.as_str()));
        }
        self.examples(h.example.as_ref(), h.examples.as_ref(), ptr);
        self.content(h.content.as_ref(), ptr);
    }

    fn headers(&mut self, hs: Option<&Map<RefOr<Header<MediaType>>>>, ptr: &Pointer) {
        for (name, h) in hs.into_iter().flatten() {
            let hptr = join(&join(ptr, Member::Headers.as_str()), name);
            if !is_token(name) {
                self.diags.error(&hptr, format!("`{name}` is not a valid header name"));
            }
            self.ref_or(h, &hptr, Self::header);
        }
    }

    fn examples(&mut self, example: Option<&Value>, examples: Option<&Map<RefOr<Example>>>, ptr: &Pointer) {
        if example.is_some() && examples.is_some() {
            self.diags.error(ptr, "`example` and `examples` are mutually exclusive");
        }
        for (k, e) in examples.into_iter().flatten() {
            self.ref_or(e, &join(&join(ptr, Member::Examples.as_str()), k), Self::example);
        }
    }

    fn example(&mut self, e: &Example, ptr: &Pointer) {
        self.unknown(&e.extra, ptr);
        let pairs = [
            (e.value.is_some(), e.external_value.is_some(), Member::Value, Member::ExternalValue),
            (e.value.is_some(), e.data_value.is_some(), Member::Value, Member::DataValue),
            (e.value.is_some(), e.serialized_value.is_some(), Member::Value, Member::SerializedValue),
            (e.serialized_value.is_some(), e.external_value.is_some(), Member::SerializedValue, Member::ExternalValue),
        ];
        for (a, b, an, bn) in pairs {
            if a && b {
                self.diags.error(ptr, format!("`{}` and `{}` are mutually exclusive", an.as_str(), bn.as_str()));
            }
        }
    }

    fn request_body(&mut self, b: &RequestBody, ptr: &Pointer) {
        self.unknown(&b.extra, ptr);
        if b.content.is_none() {
            self.diags.error(ptr, "a request body needs `content`");
        }
        self.content(b.content.as_ref(), ptr);
    }

    fn response(&mut self, r: &Response, ptr: &Pointer) {
        self.unknown(&r.extra, ptr);
        self.headers(r.headers.as_ref(), ptr);
        self.content(r.content.as_ref(), ptr);
        for (k, l) in r.links.iter().flatten() {
            self.ref_or(l, &join(&join(ptr, Member::Links.as_str()), k), Self::link);
        }
    }

    fn link(&mut self, l: &Link, ptr: &Pointer) {
        self.unknown(&l.extra, ptr);
        if let Some(id) = &l.operation_id {
            self.links.push((id.clone(), ptr.clone()));
        }
        if l.operation_id.is_some() && l.operation_ref.is_some() {
            self.diags.error(ptr, "`operationId` and `operationRef` are mutually exclusive");
        }
    }

    fn content(&mut self, c: Option<&Map<RefOr<MediaType>>>, ptr: &Pointer) {
        for (k, m) in c.into_iter().flatten() {
            self.ref_or(m, &join(&join(ptr, Member::Content.as_str()), k), Self::media_type);
        }
    }

    fn media_type(&mut self, m: &MediaType, ptr: &Pointer) {
        self.unknown(&m.extra, ptr);
        if m.encoding.is_some() && (m.prefix_encoding.is_some() || m.item_encoding.is_some()) {
            self.diags.error(ptr, "`encoding` cannot be combined with `prefixEncoding` or `itemEncoding`");
        }
        for (key, schema) in [(Member::Schema, &m.schema), (Member::ItemSchema, &m.item_schema)] {
            if let Some(schema) = schema {
                self.schema(schema, &join(ptr, key.as_str()));
            }
        }
        self.examples(m.example.as_ref(), m.examples.as_ref(), ptr);
        for (k, e) in m.encoding.iter().flatten() {
            self.encoding(e, &join(&join(ptr, Member::Encoding.as_str()), k));
        }
        for (i, e) in indexed(m.prefix_encoding.as_deref()) {
            self.encoding(e, &join(&join(ptr, Member::PrefixEncoding.as_str()), &i.to_string()));
        }
        if let Some(e) = &m.item_encoding {
            self.encoding(e, &join(ptr, Member::ItemEncoding.as_str()));
        }
    }

    fn encoding(&mut self, e: &Encoding<Header<MediaType>>, ptr: &Pointer) {
        self.unknown(&e.extra, ptr);
        if e.encoding.is_some() && (e.prefix_encoding.is_some() || e.item_encoding.is_some()) {
            self.diags.error(ptr, "`encoding` cannot be combined with `prefixEncoding` or `itemEncoding`");
        }
        self.headers(e.headers.as_ref(), ptr);
        for (k, inner) in e.encoding.iter().flatten() {
            self.encoding(inner, &join(&join(ptr, Member::Encoding.as_str()), k));
        }
        for (i, inner) in indexed(e.prefix_encoding.as_deref()) {
            self.encoding(inner, &join(&join(ptr, Member::PrefixEncoding.as_str()), &i.to_string()));
        }
        if let Some(inner) = &e.item_encoding {
            self.encoding(inner, &join(ptr, Member::ItemEncoding.as_str()));
        }
    }

    fn security_scheme(&mut self, s: &SecurityScheme, ptr: &Pointer) {
        self.unknown(&s.extra, ptr);
        let need = |v: &mut Self, ok: bool, field: Member| {
            if !ok {
                v.diags.error(ptr, format!("`{}` is required for this security scheme type", field.as_str()));
            }
        };
        match s.kind {
            SecuritySchemeType::ApiKey => {
                need(self, s.name.is_some(), Member::Name);
                need(self, s.location.is_some(), Member::In);
                if let Some(place) =
                    s.location.as_ref().filter(|p| !matches!(p.as_str(), "header" | "query" | "cookie"))
                {
                    self.diags
                        .error(ptr, format!("`in` is `{place}`: an API key goes in `header`, `query` or `cookie`"));
                }
            }
            SecuritySchemeType::Http => need(self, s.scheme.is_some(), Member::Scheme),
            SecuritySchemeType::OAuth2 => need(self, s.flows.is_some(), Member::Flows),
            SecuritySchemeType::OpenIdConnect => need(self, s.open_id_connect_url.is_some(), Member::OpenIdConnectUrl),
            SecuritySchemeType::MutualTls => {}
        }
        if let Some(f) = &s.flows {
            self.unknown(&f.extra, &join(ptr, Member::Flows.as_str()));
        }
    }

    /// Schemas are open (unknown keywords allowed); only OAS dialect objects are checked.
    fn schema(&mut self, s: &Schema, ptr: &Pointer) {
        let Schema::Object(o) = s else { return };
        self.check_ref(o.reference.as_deref(), ptr);
        if let Some(x) = &o.xml {
            let xptr = join(ptr, Keyword::Xml.as_str());
            self.unknown(&x.extra, &xptr);
            if x.node_type.is_some() && (x.attribute.is_some() || x.wrapped.is_some()) {
                self.diags.error(&xptr, "`nodeType` cannot be combined with `attribute` or `wrapped`");
            }
            if let Some(n) = &x.node_type
                && !["element", "attribute", "text", "cdata", "none"].contains(&n.as_str())
            {
                self.diags.error(join(&xptr, Member::NodeType.as_str()), format!("unknown nodeType `{n}`"));
            }
        }
        if let Some(d) = &o.discriminator {
            self.unknown(&d.extra, &join(ptr, Keyword::Discriminator.as_str()));
            for (k, target) in d.mapping.iter().flatten() {
                if target.starts_with('#') && self.resolved.get(target).is_none() {
                    self.diags.error(
                        join(&join(&join(ptr, Keyword::Discriminator.as_str()), Member::Mapping.as_str()), k),
                        format!("`{target}` does not resolve"),
                    );
                }
            }
        }
        let subs = [
            (Keyword::Not, &o.not),
            (Keyword::If, &o.if_),
            (Keyword::Then, &o.then),
            (Keyword::Else, &o.else_),
            (Keyword::Items, &o.items),
            (Keyword::Contains, &o.contains),
            (Keyword::AdditionalProperties, &o.additional_properties),
            (Keyword::PropertyNames, &o.property_names),
            (Keyword::UnevaluatedProperties, &o.unevaluated_properties),
            (Keyword::UnevaluatedItems, &o.unevaluated_items),
            (Keyword::ContentSchema, &o.content_schema),
        ];
        for (key, sub) in subs {
            if let Some(sub) = sub {
                self.schema(sub, &join(ptr, key.as_str()));
            }
        }
        for (key, list) in [
            (Keyword::AllOf, &o.all_of),
            (Keyword::AnyOf, &o.any_of),
            (Keyword::OneOf, &o.one_of),
            (Keyword::PrefixItems, &o.prefix_items),
        ] {
            for (i, sub) in list.iter().flatten().enumerate() {
                self.schema(sub, &join(&join(ptr, key.as_str()), &i.to_string()));
            }
        }
        for (key, map) in [
            (Keyword::Properties, &o.properties),
            (Keyword::PatternProperties, &o.pattern_properties),
            (Keyword::Defs, &o.defs),
            (Keyword::DependentSchemas, &o.dependent_schemas),
        ] {
            for (k, sub) in map.iter().flatten() {
                self.schema(sub, &join(&join(ptr, key.as_str()), k));
            }
        }
    }
}

/// Returns the items of an optional list with their index.
pub(crate) fn indexed<T>(items: Option<&[T]>) -> impl Iterator<Item = (usize, &T)> {
    items.into_iter().flatten().enumerate()
}
