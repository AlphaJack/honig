//! Validation of a document as written under its own version. Every rule records a diagnostic and continues.
//!
//! A 2.0 document is checked as written ([`v20`]). A 3.x document is upgraded to 3.2 and checked there ([`v32`]),
//! after [`newer_fields`] reports what its own version does not define.

pub(crate) mod default_value;
pub(crate) mod enum_type;
mod no_type;
pub(crate) mod overlap;
pub(crate) mod path_template;
pub(crate) mod schema_rules;
pub(crate) mod unsatisfiable;
pub(crate) mod v20;
pub(crate) mod v32;

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json;
use crate::json::{Fields, Keyword, Member};

/// The digits of an HTTP status code and of a range like `4XX`.
pub(crate) const STATUS_DIGITS: usize = "200".len();
use crate::json::join;
use crate::version::Version;

/// Reports fields that a 3.x document uses and that its own version does not define, with
/// pointers into that document. (The upgrades from 3.0 through 3.2 keep every location.)
pub(crate) fn newer_fields(original: &Value, version: Version, diags: &mut Diagnostics) {
    if version == Version::V32 || version == Version::V20 {
        return;
    }
    let in_31: &[(&str, &[Member])] = &[
        ("", &[Member::Webhooks, Member::JsonSchemaDialect]),
        ("info", &[Member::Summary]),
        ("license", &[Member::Identifier]),
        ("components", &[Member::PathItems]),
    ];
    let in_32: &[(&str, &[Member])] = &[
        ("", &[Member::SelfUri]),
        ("pathItem", &[Member::Query, Member::AdditionalOperations]),
        ("mediaType", &[Member::ItemSchema, Member::PrefixEncoding, Member::ItemEncoding, Member::Description]),
        ("tag", &[Member::Parent, Member::Kind, Member::Summary]),
        ("server", &[Member::Name]),
        ("response", &[Member::Summary]),
        ("example", &[Member::DataValue, Member::SerializedValue]),
        ("components", &[Member::MediaTypes]),
        ("securityScheme", &[Member::Deprecated, Member::Oauth2MetadataUrl]),
        ("flows", &[Member::DeviceAuthorization]),
        ("discriminator", &[Member::DefaultMapping]),
        ("xml", &[Member::NodeType]),
    ];
    let name = if version == Version::V30 { "3.0" } else { "3.1" };
    let mut sets: Vec<(&str, Member, &str)> = vec![];
    if version == Version::V30 {
        sets.extend(in_31.iter().flat_map(|(k, fs)| fs.iter().map(move |f| (*k, *f, "3.1"))));
    }
    sets.extend(in_32.iter().flat_map(|(k, fs)| fs.iter().map(move |f| (*k, *f, "3.2"))));
    let mut check = |kind: &str, v: &Value, ptr: &Pointer| {
        let Some(o) = v.as_object() else { return };
        for (k, f, since) in &sets {
            if *k == kind && o.has(*f) {
                let f = f.as_str();
                diags.error(join(ptr, f), format!("`{f}` is OpenAPI {since}; this document is {name}"));
            }
        }
    };
    walk_kinds(original, &mut check);
    // Values that only 3.2 defines.
    walk_values(original, &Pointer::root(), &mut |ptr, key, v| match (Member::of(key), v.as_str()) {
        (Some(Member::In), Some("querystring")) | (Some(Member::Style), Some("cookie")) => {
            diags.error(ptr, format!("`{key}: {}` is OpenAPI 3.2; this document is {name}", v.as_str().unwrap_or("")));
        }
        _ => {}
    });
}

type KindFn<'a> = dyn FnMut(&str, &Value, &Pointer) + 'a;

/// Calls `f(kind, object, pointer)` for the objects `newer_fields` knows.
fn walk_kinds(root: &Value, f: &mut KindFn<'_>) {
    f("", root, &Pointer::root());
    if let Some(info) = root.keyword(Member::Info) {
        f("info", info, &Pointer::from_escaped("/info"));
        if let Some(l) = info.keyword(Member::License) {
            f("license", l, &Pointer::from_escaped("/info/license"));
        }
    }
    for (i, t) in json::items(root.keyword(Member::Tags)) {
        f("tag", t, &join(&Pointer::from_escaped("/tags"), &i.to_string()));
    }
    kind_servers(root, &Pointer::root(), f);
    for key in [Member::Paths, Member::Webhooks] {
        for (p, item) in root.keyword(key).and_then(Value::as_object).into_iter().flatten() {
            kind_path_item(item, &join(&join(&Pointer::root(), key.as_str()), p), f);
        }
    }
    if let Some(c) = root.keyword(Member::Components) {
        kind_components(c, f);
    }
    // Schema-level objects anywhere: discriminators and xml.
    walk_values(root, &Pointer::root(), &mut |ptr, key, v| match Keyword::of(key) {
        Some(Keyword::Discriminator) => f("discriminator", v, ptr),
        Some(Keyword::Xml) => f("xml", v, ptr),
        _ => {}
    });
}

fn kind_servers(v: &Value, ptr: &Pointer, f: &mut KindFn<'_>) {
    for (i, s) in json::items(v.keyword(Member::Servers)) {
        f("server", s, &join(&join(ptr, Member::Servers.as_str()), &i.to_string()));
    }
}

fn kind_content(v: &Value, ptr: &Pointer, f: &mut KindFn<'_>) {
    for (m, mt) in json::members(v, Member::Content) {
        let p = join(&join(ptr, Member::Content.as_str()), m);
        f("mediaType", mt, &p);
        for (e, ex) in json::members(mt, Member::Examples) {
            f("example", ex, &join(&join(&p, Member::Examples.as_str()), e));
        }
    }
}

fn kind_response(r: &Value, ptr: &Pointer, f: &mut KindFn<'_>) {
    f("response", r, ptr);
    kind_content(r, ptr, f);
}

fn kind_operation(op: &Value, ptr: &Pointer, f: &mut KindFn<'_>) {
    kind_servers(op, ptr, f);
    if let Some(b) = op.keyword(Member::RequestBody) {
        kind_content(b, &join(ptr, Member::RequestBody.as_str()), f);
    }
    for (code, r) in json::members(op, Member::Responses) {
        kind_response(r, &join(&join(ptr, Member::Responses.as_str()), code), f);
    }
    for (name, callback) in json::members(op, Member::Callbacks) {
        kind_callback(callback, &join(&join(ptr, Member::Callbacks.as_str()), name), f);
    }
    for (i, p) in json::items(op.keyword(Member::Parameters)) {
        let pp = join(&join(ptr, Member::Parameters.as_str()), &i.to_string());
        kind_content(p, &pp, f);
        for (e, ex) in json::members(p, Member::Examples) {
            f("example", ex, &join(&join(&pp, Member::Examples.as_str()), e));
        }
    }
}

/// A callback maps each expression to a Path Item.
fn kind_callback(callback: &Value, ptr: &Pointer, f: &mut KindFn<'_>) {
    for (expression, item) in callback.as_object().into_iter().flatten() {
        kind_path_item(item, &join(ptr, expression), f);
    }
}

fn kind_path_item(item: &Value, ptr: &Pointer, f: &mut KindFn<'_>) {
    f("pathItem", item, ptr);
    kind_servers(item, ptr, f);
    for m in METHODS {
        if let Some(op) = item.get(*m) {
            kind_operation(op, &join(ptr, m), f);
        }
    }
}

fn kind_components(c: &Value, f: &mut KindFn<'_>) {
    f("components", c, &Pointer::from_escaped("/components"));
    for (n, r) in json::members(c, Member::Responses) {
        kind_response(r, &join(&Pointer::from_escaped("/components/responses"), n), f);
    }
    for (n, b) in json::members(c, Member::RequestBodies) {
        kind_content(b, &join(&Pointer::from_escaped("/components/requestBodies"), n), f);
    }
    for (n, e) in json::members(c, Member::Examples) {
        f("example", e, &join(&Pointer::from_escaped("/components/examples"), n));
    }
    for (n, s) in json::members(c, Member::SecuritySchemes) {
        let p = join(&Pointer::from_escaped("/components/securitySchemes"), n);
        f("securityScheme", s, &p);
        if let Some(flows) = s.keyword(Member::Flows) {
            f("flows", flows, &join(&p, Member::Flows.as_str()));
        }
    }
    for (n, callback) in json::members(c, Member::Callbacks) {
        kind_callback(callback, &join(&Pointer::from_escaped("/components/callbacks"), n), f);
    }
    for (n, item) in json::members(c, Member::PathItems) {
        kind_path_item(item, &join(&Pointer::from_escaped("/components/pathItems"), n), f);
    }
}

/// Calls `f(pointer, key, value)` for every object member depth first.
fn walk_values(v: &Value, ptr: &Pointer, f: &mut dyn FnMut(&Pointer, &str, &Value)) {
    match v {
        Value::Object(o) => {
            for (k, c) in o {
                let p = join(ptr, k);
                f(&p, k, c);
                walk_values(c, &p, f);
            }
        }
        Value::Array(a) => {
            for (i, c) in a.iter().enumerate() {
                walk_values(c, &join(ptr, &i.to_string()), f);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

use crate::json::Pointer;
use crate::spec::METHODS;
