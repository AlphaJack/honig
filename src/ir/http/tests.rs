use crate::ir::names::Name;

/// Variant names are API: the reason phrases of the `http` crate must keep giving the names users match on. A
/// phrase that it renames fails here before it renames a variant in generated code.
#[test]
fn statuses_keep_their_variant_names() {
    let names = [
        (200, "Ok"),
        (203, "NonAuthoritativeInformation"),
        (207, "MultiStatus"),
        (226, "ImUsed"),
        (414, "UriTooLong"),
        (413, "PayloadTooLarge"),
        (418, "I M A Teapot"),
        (422, "UnprocessableEntity"),
        (505, "HttpVersionNotSupported"),
        (599, "Status599"),
    ];
    for (code, name) in names {
        assert_eq!(super::status_name(code), Name::new(name), "{code}");
    }
    assert_eq!(super::responses::range_name(4), Name::new("ClientError"));
    assert_eq!(super::responses::range_name(9), Name::new("Status9XX"));
}

use serde_json::{Value, json};

use super::params::style_of;
use super::{Location, Status, Style, range_codes};
use crate::diag::Diagnostics;
use crate::ir::Api;
use crate::ir::names::Reserved;
use crate::ir::types::{Leaf, Ty};
use crate::json::Doc;

/// Returns the IR of a description with `paths` and `components`, and its diagnostics, with `reserved` types.
fn api_with(paths: &Value, components: &Value, reserved: Reserved<'_>) -> (Api, Diagnostics) {
    let doc = Doc::new(json!({"openapi": "3.2.0", "paths": paths, "components": components}));
    let mut d = Diagnostics::default();
    let api = crate::ir::build_with(&doc, &mut d, &crate::ir::BuildOptions { reserved, ..Default::default() });
    (api, d)
}

/// Returns the IR of a description with `paths` and `components`, and its diagnostics.
fn api(paths: &Value, components: &Value) -> (Api, Diagnostics) {
    api_with(paths, components, Reserved::default())
}

/// Returns an operation `get` of `/p` with `op` merged into it.
fn get(op: &Value) -> Value {
    let mut out = json!({"operationId": "get", "responses": {"200": {"description": "Ok."}}});
    for (k, v) in op.as_object().expect("an object") {
        out[k] = v.clone();
    }
    json!({"/p": {"get": out}})
}

/// Returns the type of the request body `media` of `schema`, with the media type object `extra` merged into it.
fn body_ty(media: &str, extra: &Value) -> Ty {
    let mut obj = json!({});
    for (k, v) in extra.as_object().expect("an object") {
        obj[k] = v.clone();
    }
    let paths = json!({"/p": {"post": {"operationId": "post", "requestBody": {"content": {media: obj}},
        "responses": {"204": {"description": "Ok."}}}}});
    let (api, _) = api(&paths, &json!({}));
    api.http.operations[0].body.as_ref().expect("a body").contents[0].ty.clone()
}

#[test]
fn a_range_has_the_hundred_codes_of_its_class() {
    assert_eq!(range_codes(2), 200..300);
    assert_eq!(range_codes(4), 400..500);
}

/// A style that a parameter names is its style, wherever the parameter is.
#[test]
fn a_named_style_wins_over_the_location() {
    assert_eq!(style_of(Some("form"), Location::Path), Style::Form);
    assert_eq!(style_of(Some("simple"), Location::Query), Style::Simple);
}

/// A body of a type that the target writes itself refers to that type.
#[test]
fn a_reserved_alias_in_a_body_is_the_type_it_aliases() {
    let paths = json!({"/p": {"post": {"operationId": "post", "requestBody": {"content": {"application/json":
        {"schema": {"$ref": "#/components/schemas/String"}}}}, "responses": {"204": {"description": "Ok."}}}}});
    let reserved = Reserved { types: &["String"], operations: &[] };
    let (api, _) = api_with(&paths, &json!({"schemas": {"String": {"type": "string"}}}), reserved);
    assert_eq!(api.http.operations[0].body.as_ref().expect("a body").contents[0].ty, Ty::Leaf(Leaf::String));
}

/// An operation whose name another takes is numbered, with a warning that names the one that keeps it.
#[test]
fn an_operation_that_loses_its_name_says_which_keeps_it() {
    let op = |id: &str| json!({"operationId": id, "responses": {"204": {"description": "Ok."}}});
    let (_, d) = api(&json!({"/a": {"get": op("listOrders")}, "/b": {"get": op("list_orders")}}), &json!({}));
    assert!(
        d.iter().any(|x| x.message.contains("`/paths/~1a/get`") || x.message.contains("`/paths/~1b/get`")),
        "{d:#?}"
    );
}

/// A required `Authorization` header points at security schemes. Any other header that Honig sets says so.
#[test]
fn a_required_authorization_header_points_at_security_schemes() {
    let header = |name: &str, required: bool| json!({"name": name, "in": "header", "required": required, "schema": {"type": "string"}});
    let schemes = |param: Value| {
        let (_, d) = api(&get(&json!({"parameters": [param]})), &json!({}));
        d.iter().any(|x| x.message.contains("Describe authentication with a security scheme"))
    };
    assert!(schemes(header("Authorization", true)));
    assert!(!schemes(header("Authorization", false)));
    assert!(!schemes(header("Accept", true)));
}

/// A key of `content` that is no media type is left out with a warning: `Accept` and `Content-Type` cannot carry it. A
/// range is one.
#[test]
fn a_key_that_is_no_media_type_is_left_out() {
    let content = json!({"": {}, "PDF": {}, "application/": {}, "image/*": {}, "*/*": {}});
    let (api, d) = api(&get(&json!({"responses": {"200": {"description": "Ok.", "content": content}}})), &json!({}));
    let media: Vec<&str> = api.http.operations[0].responses[0].contents.iter().map(|c| c.media.as_str()).collect();
    assert_eq!(media, ["image/*", "*/*"]);
    let at: Vec<String> = d.iter().map(|x| x.pointer.to_string()).collect();
    let content = "/paths/~1p/get/responses/200/content";
    assert_eq!(at, ["", "PDF", "application~1"].map(|key| format!("{content}/{key}")));
}

/// A required parameter has no default: it is always sent.
#[test]
fn a_required_parameter_has_no_default() {
    let param = |required: bool| {
        json!({"name": "limit", "in": "query", "required": required,
        "schema": {"type": "integer", "default": 10}})
    };
    let default = |required: bool| {
        api(&get(&json!({"parameters": [param(required)]})), &json!({})).0.http.operations[0].params[0].default.clone()
    };
    assert_eq!(default(false), Some(json!(10)));
    assert_eq!(default(true), None);
}

/// A form property with a `style` alone has its own style.
#[test]
fn a_style_alone_makes_a_form_style() {
    let form = json!({"schema": {"type": "object", "properties": {"tags": {"type": "array", "items": {"type": "string"}}}},
        "encoding": {"tags": {"style": "spaceDelimited"}}});
    let paths = json!({"/p": {"post": {"operationId": "post", "requestBody": {"content": {"application/x-www-form-urlencoded": form}},
        "responses": {"204": {"description": "Ok."}}}}});
    let (api, _) = api(&paths, &json!({}));
    let styles = &api.http.operations[0].body.as_ref().expect("a body").contents[0].form_styles;
    assert_eq!(styles.iter().map(|(p, s, ..)| (p.as_str(), *s)).collect::<Vec<_>>(), [("tags", Style::SpaceDelimited)]);
}

/// The media type of a part is its `encoding.contentType`, else its `contentMediaType`.
#[test]
fn the_encoding_of_a_part_wins_over_its_content_media_type() {
    let multipart = json!({"schema": {"type": "object", "properties": {
            "photo": {"contentMediaType": "image/png"}, "scan": {"contentMediaType": "image/jpeg"}}},
        "encoding": {"photo": {"contentType": "image/webp"}}});
    let paths = json!({"/p": {"post": {"operationId": "post", "requestBody": {"content": {"multipart/form-data": multipart}},
        "responses": {"204": {"description": "Ok."}}}}});
    let (api, _) = api(&paths, &json!({}));
    let mut parts = api.http.operations[0].body.as_ref().expect("a body").contents[0].encoding.clone();
    parts.sort();
    assert_eq!(parts, [("photo".to_owned(), "image/webp".to_owned()), ("scan".to_owned(), "image/jpeg".to_owned())]);
}

/// A text body is a string unless its schema limits the text.
#[test]
fn a_text_body_is_a_string_unless_its_schema_limits_it() {
    assert_eq!(body_ty("text/plain", &json!({"schema": {"type": "integer"}})), Ty::Leaf(Leaf::String));
}

/// A part of `multipart/mixed` is bytes only when its schema is empty and its media type is binary.
#[test]
fn a_mixed_part_is_bytes_when_empty_and_binary() {
    let part = |schema: Value, encoding: Value| {
        let Ty::Vec(item) = body_ty("multipart/mixed", &json!({"itemSchema": schema, "itemEncoding": encoding})) else {
            panic!("a list")
        };
        *item
    };
    assert_eq!(part(json!({}), json!({})), Ty::Leaf(Leaf::Binary));
    assert_eq!(part(json!({"type": "string"}), json!({})), Ty::Leaf(Leaf::String));
    assert_eq!(part(json!({}), json!({"contentType": "application/json"})), Ty::Leaf(Leaf::Any));
}

/// A `3XX` that the description declares covers the `304` of a conditional request.
#[test]
fn a_declared_redirect_range_covers_not_modified() {
    let op = json!({"parameters": [{"name": "If-None-Match", "in": "header", "schema": {"type": "string"}}],
        "responses": {"200": {"description": "Ok."}, "3XX": {"description": "Elsewhere."}}});
    let (api, _) = api(&get(&op), &json!({}));
    let statuses: Vec<_> = api.http.operations[0].responses.iter().map(|r| r.status).collect();
    assert_eq!(statuses, [Status::Code(200), Status::Range(3)]);
}

/// A link by `operationRef` checks its parameters against the operation that it points at.
#[test]
fn a_link_by_pointer_checks_the_parameters_of_its_target() {
    let id = json!([{"name": "id", "in": "query", "schema": {"type": "string"}}]);
    let paths = json!({
        "/a": {"get": {"operationId": "a", "parameters": id, "responses": {"200": {"description": "Ok.",
            "links": {"next": {"operationRef": "#/paths/~1b/get", "parameters": {"id": "$request.query.id"}}}}}}},
        "/b": {"get": {"operationId": "b", "responses": {"204": {"description": "Ok."}}}}
    });
    let (_, d) = api(&paths, &json!({}));
    assert!(d.iter().any(|x| x.message.contains("a parameter that its target operation does not have")), "{d:#?}");
}

/// Scopes of two schemes never clash: each scheme has its own scope enum.
#[test]
fn scopes_of_two_schemes_do_not_clash() {
    let oauth = |scopes: Value| json!({"type": "oauth2", "flows": {"clientCredentials": {"tokenUrl": "https://example.com/token", "scopes": scopes}}});
    let components = json!({"securitySchemes": {"partner": oauth(json!({"read:user": "Read."})), "admin": oauth(json!({"read_user": "Read."}))}});
    let (_, d) = api(&get(&json!({"security": [{"admin": ["read_user"]}]})), &components);
    assert!(!d.iter().any(|x| x.message.contains("are one variant of its scope enum")), "{d:#?}");
}

/// Two operations that map to one Rust name: the one numbered warns and names the one that keeps the name.
#[test]
fn a_renamed_operation_names_the_one_that_keeps_its_name() {
    let ok = json!({"204": {"description": "Done."}});
    let paths = json!({
        "/a": {"get": {"operationId": "listOrders", "responses": ok}},
        "/b": {"get": {"operationId": "list_orders", "responses": ok}},
    });
    let (_, d) = api(&paths, &json!({}));
    let warned: Vec<_> = d.iter().filter(|x| x.message.contains("map to the same item")).collect();
    let [w] = warned[..] else { panic!("{d:#?}") };
    assert!(w.message.contains("`/paths/~1b/get`") || w.message.contains("`/paths/~1a/get`"), "{w:#?}");
    assert!(!w.message.contains(&format!("`{}`", w.pointer)), "names the other operation: {w:#?}");
}

/// An operation of `additionalOperations` sends its callbacks like one of a fixed method.
#[test]
fn an_additional_operation_has_its_callbacks() {
    let hook = json!({"{$request.body#/url}": {"post": {"responses": {"204": {"description": "Received."}}}}});
    let copy = json!({"operationId": "copyProduct", "callbacks": {"productCopied": hook},
        "responses": {"201": {"description": "Copied."}}});
    let (api, d) = api(&json!({"/products": {"additionalOperations": {"COPY": copy}}}), &json!({}));
    assert!(d.is_empty(), "{d:?}");
    let callbacks: Vec<&str> = api
        .http
        .operations
        .iter()
        .filter_map(|op| match &op.kind {
            super::OpKind::Callback { name, .. } => Some(name.as_str()),
            super::OpKind::Path | super::OpKind::Webhook { .. } => None,
        })
        .collect();
    assert_eq!(callbacks, ["productCopied"]);
}

/// A parameter of the operation replaces the one of its path item with the same `in` and `name`, also where `in` is
/// none that Honig knows.
#[test]
fn an_operation_parameter_replaces_the_one_of_its_path_item() {
    let param = |name: &str, location: &str| json!({"name": name, "in": location, "schema": {"type": "string"}});
    let mut paths = get(&json!({"parameters": [param("sku", "header"), param("lot", "shelf")]}));
    paths["/p"]["parameters"] = json!([param("SKU", "header"), param("lot", "shelf"), param("lot", "query")]);
    let (api, _) = api(&paths, &json!({}));
    let wires: Vec<&str> = api.http.operations[0].params.iter().map(|p| p.wire.as_str()).collect();
    assert_eq!(wires, ["sku", "lot", "lot"]);
}
