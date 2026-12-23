//! Shape of the generated code that only a compiled crate would otherwise
//! catch. That is adapter features, per-operation servers and `Default` on `Params`.

use super::common;
use crate::settings::ClientSettings;

use crate::json::Pointer;
use serde_json::json;

/// The `pub mod <op> { ... }` block of `operations.rs`.
fn op_module<'a>(ops: &'a str, op: &str) -> &'a str {
    let header = format!("pub mod {op} {{");
    let (_, rest) = ops.split_once(&header).unwrap_or_else(|| panic!("no module {op}"));
    rest.split_once("\npub mod ").map_or(rest, |(module, _)| module)
}

/// Returns `code` without its modules `builders` and `optional`, whose types have an `impl` of their own.
fn without_builders(code: &str) -> String {
    let mut out = Vec::new();
    let mut end: Option<String> = None;
    for line in code.lines() {
        match &end {
            Some(close) if line == close => end = None,
            Some(_) => {}
            None if ["pub mod builders {", "pub mod optional {"].contains(&line.trim_start()) => {
                end = Some(format!("{}}}", " ".repeat(line.len() - line.trim_start().len())));
            }
            None => out.push(line),
        }
    }
    out.join("\n")
}

fn operations() -> String {
    let doc = common::spec(
        "3.1.0",
        &json!({
            "/a": {"get": {
                "operationId": "a",
                "servers": [{"url": "https://a.example.com"}],
                "parameters": [{"name": "q", "in": "query", "schema": {"type": "string"}}],
                "responses": {"204": {"description": "ok"}},
            }},
            // A required parameter whose type has no `Default`: an open string enum.
            "/b": {"get": {
                "operationId": "b",
                "parameters": [{"name": "kind", "in": "query", "required": true, "schema": {"type": "string", "enum": ["x", "y"]}}],
                "responses": {"204": {"description": "ok"}},
            }},
            // A required body: defaults when its one media type does.
            "/d": {"post": {
                "operationId": "d",
                "requestBody": {"required": true, "content": {"application/json": {"schema": {"type": "object", "properties": {"n": {"type": "integer"}}}}}},
                "responses": {"204": {"description": "ok"}},
            }},
            // A required body with two media types is an enum: no default. Its
            // multipart part header is left out of samples (the sample may be JSON).
            "/e": {"post": {
                "operationId": "e",
                "requestBody": {"required": true, "content": {
                    "application/json": {"schema": {"type": "object", "properties": {"n": {"type": "integer"}}}},
                    "multipart/form-data": {
                        "schema": {"type": "object", "properties": {"file": {"type": "string", "format": "binary"}}},
                        "encoding": {"file": {"headers": {"X-Sum": {"schema": {"type": "string"}}}}},
                    },
                }},
                "responses": {"204": {"description": "ok"}},
            }},
            // A multipart-only body: its part header is sampled like any parameter.
            "/f": {"post": {
                "operationId": "f",
                "requestBody": {"required": true, "content": {"multipart/form-data": {
                    "schema": {"type": "object", "properties": {"file": {"type": "string", "format": "binary"}}},
                    "encoding": {"file": {"headers": {"X-Sum": {"schema": {"type": "string"}}}}},
                }}},
                "responses": {"204": {"description": "ok"}},
            }},
            // An optional body of that type defaults to `None`.
            "/c": {"post": {
                "operationId": "c",
                "requestBody": {"content": {"application/json": {"schema": {"type": "string", "enum": ["x", "y"]}}}},
                "responses": {"204": {"description": "ok"}},
            }},
        }),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    common::file(&files, "operations.rs").to_owned()
}

#[test]
fn only_operations_with_their_own_servers_get_servers() {
    let ops = operations();
    let a = op_module(&ops, "a");
    assert!(a.contains("pub const SERVERS: &[::honig::ServerUrl]") && a.contains("\"https://a.example.com\""), "{ops}");
    assert!(!op_module(&ops, "b").contains("SERVERS"), "{ops}");
}

/// Two operations may declare a callback of the same name: `Webhook` has a variant for the callback of each, named
/// after the operation and the callback, and so are their methods. A webhook is named after itself.
#[test]
fn callbacks_of_two_operations_share_a_name() {
    let callback = json!({"productCreated": {"{$request.body#/url}": {"post": {
        "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
        "responses": {"204": {"description": "received"}}}}}});
    let op = |id: &str| {
        json!({"post": {"operationId": id, "callbacks": callback,
        "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
        "responses": {"201": {"description": "created"}}}})
    };
    let mut doc =
        common::spec("3.2.0", &json!({"/products": op("createProduct"), "/imports": op("importProducts")}), &json!({}));
    doc["webhooks"] = json!({"newProduct": {"post": {"responses": {"200": {"description": "received"}}}}});
    let server = common::generated(&doc, "server.rs");
    for variant in ["NewProduct,", "CreateProductProductCreated,", "ImportProductsProductCreated,"] {
        assert!(server.contains(variant), "{variant} in {server}");
    }
    for method in ["fn new_product(", "fn create_product_product_created(", "fn import_products_product_created("] {
        assert!(server.contains(method), "{method} in {server}");
    }
}

/// A callback of one operation is named after itself, with the method when it has two. Its URL function takes no
/// `Exchange` when the expression reads only the parameters. A callback whose name an operation already has fails.
#[test]
fn a_callback_is_named_after_itself() {
    let body = json!({"content": {"application/json": {"schema": {"type": "object"}}}});
    let received = json!({"204": {"description": "received"}});
    let hook = json!({"requestBody": body, "responses": received});
    let create = |callbacks: serde_json::Value| {
        json!({"post": {"operationId": "createProduct", "callbacks": callbacks,
            "parameters": [{"name": "notify", "in": "query", "schema": {"type": "string"}}],
            "requestBody": body, "responses": {"201": {"description": "created"}}}})
    };
    let one = json!({"productCreated": {"{$request.query.notify}": {"post": hook}},
        "productSold": {"{$request.query.notify}": {"post": hook, "put": hook}}});
    let doc = common::spec("3.2.0", &json!({"/products": create(one)}), &json!({}));
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let server = common::file(&files, "server.rs");
    for found in
        ["ProductCreated,", "ProductSold,", "fn product_created(", "fn product_sold_post(", "fn product_sold_put("]
    {
        assert!(server.contains(found), "{found} in {server}");
    }
    let ops = common::squash(common::file(&files, "operations.rs"));
    assert!(ops.contains("pubfnproduct_created_url(request:&super::Params)->Option<String>"), "{ops}");
    let clash = json!({"productCreated": {"{$request.query.notify}": {"post": hook}}});
    let other = json!({"get": {"operationId": "productCreated", "responses": received}});
    let doc = common::spec("3.2.0", &json!({"/products": create(clash), "/created": other}), &json!({}));
    let (_, diags) = common::build(&doc, &[]);
    assert!(
        diags.iter().any(|d| d.contains("callbacks/productCreated") && d.contains("same item in Rust")),
        "{diags:?}"
    );
}

/// An operation whose only alternative is one scheme gets that scheme's value: its `Security` is the associated type.
/// Two alternatives keep the enum, so the handler decides between them.
#[test]
fn one_scheme_alone_is_the_security_value() {
    let op = |id: &str, security: serde_json::Value| json!({"get": {"operationId": id, "security": security, "responses": {"204": {"description": "done"}}}});
    let schemes = json!({"securitySchemes": {
        "key": {"type": "apiKey", "in": "header", "name": "X-Key"}, "token": {"type": "http", "scheme": "bearer"}}});
    let paths = json!({"/a": op("a", json!([{"key": []}])), "/b": op("b", json!([{"key": []}, {"token": []}]))});
    let files = common::generate(&common::spec("3.2.0", &paths, &schemes), &[], &crate::emit::Options::default())
        .unwrap()
        .files;
    let ops = common::squash(common::file(&files, "operations.rs"));
    assert!(ops.contains("pubtypeSecurity<A>=<Aassuper::Schemes>::Key;"), "{ops}");
    assert!(ops.contains("pubenumSecurity<A:super::Schemes>{Key(A::Key),Token(A::Token)}"), "{ops}");
}

/// `operations` is what the client and the server share, so it refers to neither: they refer to it. An operation
/// with security, of the main side and of the webhook side, is where it used to.
#[test]
fn operations_refer_to_neither_the_client_nor_the_server() {
    let schemes = json!({"securitySchemes": {
        "key": {"type": "apiKey", "in": "header", "name": "X-Key"}, "token": {"type": "http", "scheme": "bearer"}}});
    let op = |id: &str| json!({"operationId": id, "security": [{"key": []}, {"token": []}], "responses": {"204": {"description": "done"}}});
    let mut doc = common::spec("3.2.0", &json!({"/a": {"get": op("a")}}), &schemes);
    doc["webhooks"] = json!({"ping": {"post": op("ping")}});
    let ops = common::squash(&common::generated(&doc, "operations.rs"));
    assert!(ops.contains("pubenumSecurity<A:super::WebhookSchemes>"), "{ops}");
    for side in ["client::", "server::"] {
        assert!(!ops.contains(side), "{side} in {ops}");
    }
}

/// A branch of a union that a check decodes the value as is numbered by the text of its schema with sorted keys, so a
/// reorder of the branches or of their keys renames none of them.
#[test]
fn a_checked_branch_is_numbered_by_its_schema() {
    let array = |keys_first: bool| {
        if keys_first {
            json!({"type": "array", "prefixItems": [{"type": "string"}]})
        } else {
            json!({"prefixItems": [{"type": "string"}], "type": "array"})
        }
    };
    for (branches, keys_first) in [(0, true), (1, true), (1, false)] {
        let mut any_of = vec![array(keys_first), json!({"type": "string"})];
        any_of.rotate_left(branches);
        let crate_ = json!({"anyOf": any_of, "unevaluatedItems": false});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Crate": crate_}}));
        let types = common::generated(&doc, "types.rs");
        assert!(types.contains("pub struct CrateAnyOf0(pub(super) Vec<serde_json::Value>);"), "{types}");
    }
}

/// Of types that are one type (identical inline types, checked types of one base and keywords, one subschema reached from two
/// places) the one with the shortest name, then the first in order, is declared, whatever the order of the components.
#[test]
fn the_shortest_name_of_identical_types_is_kept() {
    // `code` and `sku` have other roles: they stay two types, and one checks for both.
    let object = |code: &str| {
        json!({"type": "object", "properties": {
            "kind": {"type": "string", "enum": ["box", "crate"]},
            code: {"type": "string", "pattern": "^[a-z]+$"},
            "tags": {"type": "array", "items": {"type": "string"}, "contains": {"const": "vip"}}}})
    };
    for names in [[("Badge", "code"), ("Product", "sku")], [("Product", "sku"), ("Badge", "code")]] {
        let schemas: serde_json::Map<String, serde_json::Value> =
            names.iter().map(|(n, code)| ((*n).to_owned(), object(code))).collect();
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": schemas}));
        let types = common::squash(&common::generated(&doc, "types.rs"));
        for kept in ["pubtypeProductKind=BadgeKind;", "pubstructBadgeTagsContains;"] {
            assert!(types.contains(kept), "{kept} in {types}");
        }
    }
}

/// A schema of `items` alone, with no `prefixItems`, checks every item from the first: no `.skip(0)`, which clippy
/// denies.
#[test]
fn items_without_a_prefix_skip_nothing() {
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Holds": {"items": {"type": "string"}}}}));
    let types = common::generated(&doc, "types.rs");
    assert!(types.contains("items.iter().enumerate()") && !types.contains(".skip(0)"), "{types}");
}

/// The receiving side of webhooks is the module `webhooks`, with the names of the main side: `api::webhooks::Api`, not
/// six names with a `Webhook` prefix at the root.
#[test]
fn the_webhook_side_is_a_module_with_the_names_of_the_main_side() {
    let ok = json!({"responses": {"204": {"description": "ok"}}});
    let mut doc = common::spec("3.2.0", &json!({"/a": {"get": ok}}), &json!({}));
    doc["webhooks"] = json!({"ping": {"post": ok}});
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let root = common::squash(common::file(&files, "mod.rs"));
    assert!(
        root.contains("pubuseserver::{Api,Context,OperationRequest,RejectedRequest,Server,Problem,webhooks};"),
        "{root}"
    );
    let server = common::squash(common::file(&files, "server.rs"));
    for item in ["pubmodwebhooks{", "pubtraitApi:", "pubenumWebhook{", "pubfnserve<A:Api>", "pubtypeContext="] {
        assert!(server.matches(item).count() >= 1, "{item} in {server}");
    }
    assert_eq!(server.matches("pubtraitApi:").count(), 2, "one `Api` per side: {server}");
}

/// A `false` or `null` default of a parameter is built at once (`or`), one that allocates only when it is missing
/// (`or_else`). A crate whose `serde_json` keeps no order reports the closure of a cheap default.
#[test]
fn a_cheap_parameter_default_is_built_at_once() {
    let param = |name: &str, default: serde_json::Value| json!({"name": name, "in": "query", "schema": {"type": default_type(&default), "default": default}});
    let get = json!({"get": {"operationId": "a", "parameters": [param("sealed", json!(false)), param("tag", json!("honey"))],
        "responses": {"204": {"description": "ok"}}}});
    let files = common::generate(
        &common::spec("3.2.0", &json!({"/a": get}), &json!({})),
        &[],
        &crate::emit::Options::default(),
    )
    .unwrap()
    .files;
    let server = common::squash(common::file(&files, "operations.rs"));
    assert!(server.contains(".or(Some(serde_json::Value::Bool(false)))"), "{server}");
    assert!(server.contains(".or_else(||Some(serde_json::Value::String(\"honey\".to_owned())))"), "{server}");
}

/// The JSON Schema `type` of `v`.
fn default_type(v: &serde_json::Value) -> &'static str {
    if v.is_boolean() { "boolean" } else { "string" }
}

/// Past one chunk of operations, a last chunk of one operation calls it without a `match` of one `_` arm.
#[test]
fn a_dispatch_chunk_of_one_operation_has_no_match() {
    let get = |id: String| json!({"get": {"operationId": id, "responses": {"204": {"description": "ok"}}}});
    let paths: serde_json::Map<String, serde_json::Value> =
        (0..26).map(|i| (format!("/jars/{i}"), get(format!("jar{i}")))).collect();
    let doc = common::spec("3.2.0", &serde_json::Value::Object(paths), &json!({}));
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let server = common::squash(common::file(&files, "server.rs"));
    assert!(server.contains("fndispatch_1<A:Api>(_:usize,routes:"), "{server}");
    assert!(!server.contains("matchat{_=>"), "{server}");
}

/// Alternatives of one scheme with other scopes share a variant: consecutive ones are matched as one range.
#[test]
fn consecutive_alternatives_of_one_variant_are_a_range() {
    let flows = json!({"clientCredentials": {"tokenUrl": "https://shop.example.com/token",
        "scopes": {"orders:read": "read", "orders:write": "write", "orders:refund": "refund"}}});
    let schemes = json!({"securitySchemes": {"account": {"type": "oauth2", "flows": flows}}});
    let security = json!([{"account": ["orders:read"]}, {"account": ["orders:write"]}, {"account": ["orders:refund"]}]);
    let paths = json!({"/orders": {"get": {"operationId": "listOrders", "security": security,
        "responses": {"204": {"description": "ok"}}}}});
    let files = common::generate(&common::spec("3.2.0", &paths, &schemes), &[], &crate::emit::Options::default())
        .unwrap()
        .files;
    let ops = common::squash(common::file(&files, "operations.rs"));
    assert!(ops.contains("0..=2=>"), "{ops}");
}

/// A callback URL with no runtime expression is the text itself, not a JSON string mapped to text.
#[test]
fn a_constant_callback_url_is_its_text() {
    let hook = json!({"post": {"responses": {"204": {"description": "received"}}}});
    let paths = json!({"/reports": {"post": {"operationId": "createReport",
        "callbacks": {"reportReady": {"https://hooks.example.com/reports": hook}},
        "responses": {"202": {"description": "accepted"}}}}});
    let files = common::generate(&common::spec("3.2.0", &paths, &json!({})), &[], &crate::emit::Options::default())
        .unwrap()
        .files;
    let ops = common::squash(common::file(&files, "operations.rs"));
    assert!(ops.contains("Some(\"https://hooks.example.com/reports\".to_owned())}"), "{ops}");
    assert!(!ops.contains("value_text"), "{ops}");
}

/// A handler returns its operation's `Response` or an error that the server answers, with no alias of `Result`.
#[test]
fn a_handler_returns_its_operations_result() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "responses": {"204": {"description": "done"}}}}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(!ops.contains("pub type Result"), "{ops}");
    let server = common::file(&files, "server.rs");
    assert!(server.contains("Output = Result<ops::a::Response, ApiError>>"), "{server}");
}

/// Honig's checked text of a format has one path in the module: `api::UuidStr`, never `types::UuidStr`.
#[test]
fn a_format_str_is_reached_through_the_root() {
    let id = json!({"type": "object", "properties": {"id": {"type": "string", "format": "uuid"}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Item": id}}));
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let types = common::file(&files, "types.rs");
    assert!(!types.contains("pub use ::honig::"), "{types}");
    let root = common::file(&files, "mod.rs");
    assert!(root.contains("UuidStr"), "{root}");
}

/// The root skips rustfmt once for itself and its children, and re-exports each module in one `pub use`.
#[test]
fn the_root_skips_rustfmt_once_and_re_exports_each_module_once() {
    let ok = json!({"responses": {"204": {"description": "ok"}}});
    let mut doc = common::spec("3.2.0", &json!({"/a": {"get": ok}}), &json!({}));
    doc["webhooks"] = json!({"ping": {"post": ok}});
    let root = common::generated(&doc, "mod.rs");
    assert_eq!(root.matches("rustfmt::skip").count(), 1, "{root}");
    assert_eq!(root.matches("pub use client::").count(), 1, "{root}");
    assert_eq!(root.matches("pub use server::").count(), 1, "{root}");
}

/// A `oneOf` branch that only lists `required` is counted by its names: no type of its own decodes the value.
#[test]
fn a_required_only_branch_is_counted_by_its_names() {
    let contact = json!({"type": "object", "properties": {"email": {"type": "string"}, "phone": {"type": "string"}},
        "oneOf": [{"required": ["email"]}, {"required": ["phone"], "description": "by phone"}]});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Contact": contact}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains(r#"json.contains_key("phone")"#), "{types}");
    assert!(!types.contains("NotChecked"), "{types}");
}

/// A default object or list is written as a Rust value, not parsed from its JSON text on each decode. A map stays text.
#[test]
fn a_default_object_or_list_is_a_rust_value() {
    let frame = json!({"type": "object", "properties": {"color": {"type": "string"}, "width": {"type": "integer"}}});
    let note = json!({"type": "object", "properties": {
        "frame": {"$ref": "#/components/schemas/Frame", "default": {"color": "white", "width": 2}},
        "sizes": {"type": "array", "items": {"type": "integer"}, "default": [320, 640]},
        "labels": {"type": "object", "additionalProperties": {"type": "string"}, "default": {"en": "Honey"}}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Frame": frame, "Note": note}}));
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let types = common::squash(common::file(&files, "types.rs"));
    let frame = common::squash(r#"Frame { color: Some("white".to_owned()), width: Some(2i64) }"#);
    assert!(types.contains(&frame), "{types}");
    assert!(types.contains(&common::squash("vec![320i64, 640i64]")), "{types}");
    assert_eq!(types.matches("json_decode(").count(), 1, "only the map: {types}");
}

/// Enums of the same values write their impls through a runtime macro that takes their values: no file writes a
/// macro of its own.
#[test]
fn identical_types_share_runtime_macros() {
    let kind = json!({"type": "string", "enum": ["a", "b"]});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Kind": kind, "Sort": kind}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(!types.contains("macro_rules!"), "{types}");
    assert!(types.contains(r#"::honig::str_enum_impls!(Sort { A => "a", B => "b" });"#), "{types}");
}

/// A struct with a required field has no `Default`: `Error { code, ..Default::default() }` would still compile after the
/// description adds a required field, and the new field would start as an empty value. One without has it.
#[test]
fn a_struct_with_a_required_field_has_no_default() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Error": {"type": "object", "required": ["code"], "properties": {"code": {"type": "string"}}},
            "Filter": {"type": "object", "properties": {"q": {"type": "string"}}}
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let derive_of = |name: &str| {
        let (before, _) = types.split_once(&format!("pub struct {name} ")).expect("the struct");
        before.rsplit_once("#[derive(").expect("a derive").1.split(")]").next().unwrap_or_default().to_owned()
    };
    assert!(!derive_of("Error").contains("Default"), "{types}");
    assert!(derive_of("Filter").contains("Default"), "{types}");
}

/// `into_result` gives a `Success` struct that names the body and each header, whatever their types: fields keep their
/// names when the description adds a header or reorders them.
#[test]
fn into_result_names_each_value() {
    let header = |schema: serde_json::Value| json!({"schema": schema});
    let responses = |second: serde_json::Value| json!({"200": {"description": "ok", "headers": {"ETag": header(json!({"type": "string"})), "Rev": header(second)}}});
    let ops = |second: serde_json::Value| {
        let paths = json!({"/a": {"get": {"operationId": "a", "responses": responses(second)}}});
        let doc = common::spec("3.2.0", &paths, &json!({}));
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "operations.rs")
            .to_owned()
    };
    let same = ops(json!({"type": "string"}));
    assert!(!same.contains("pub type Success"), "{same}");
    assert!(
        same.contains("pub struct Success {\n        pub etag: Option<String>,\n        pub rev: Option<String>"),
        "{same}"
    );
    assert!(same.contains("pub fn into_result(self) -> Result<Success, ErrorResponse>"), "{same}");
    let different = ops(json!({"type": "integer"}));
    assert!(
        different.contains("pub struct Success {\n        pub etag: Option<String>,\n        pub rev: Option<i64>"),
        "{different}"
    );
}

/// A checked integer with only bounds has a `const fn new` that returns an `Option`: in a constant, `expect` makes a
/// literal outside them a build error. One that another keyword also limits has none: the check cannot run in a
/// `const fn`.
#[test]
fn a_bounded_integer_has_a_const_constructor() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Limit": {"type": "integer", "minimum": 1, "maximum": 100},
            "Level": {"type": "integer", "exclusiveMinimum": 0},
            "Even": {"type": "integer", "minimum": 0, "multipleOf": 2},
            "Rank": {"type": "integer", "format": "uint8", "maximum": 9}
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let has = |name: &str| {
        let (before, _) = types.split_once(&format!("::honig::checked_num_impls!({name},")).expect("the type");
        before.rsplit_once("impl ").is_some_and(|(_, last)| {
            last.starts_with(&format!("{name} {{")) && last.contains("const fn new(value: i64) -> Option<Self>")
        })
    };
    assert!(has("Limit") && has("Level"), "{types}");
    assert!(!has("Even"), "{types}");
}

/// A checked integer that its bounds keep from 0 to `u16::MAX` converts into a `usize`: a count on every target. One
/// that can be negative or larger does not.
#[test]
fn an_integer_within_u16_converts_into_usize() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Limit": {"type": "integer", "minimum": 1, "maximum": 100},
            "Page": {"type": "integer", "exclusiveMinimum": -1, "exclusiveMaximum": 65536},
            "Rank": {"type": "integer", "format": "uint8", "maximum": 9},
            "Unbounded": {"type": "integer", "minimum": 0},
            "Signed": {"type": "integer", "minimum": -1, "maximum": 100},
            "Wide": {"type": "integer", "minimum": 0, "maximum": 65536}
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let counts = |name: &str| types.contains(&format!("::honig::checked_num_impls!({name}, i64, usize);"));
    assert!(counts("Limit") && counts("Page"), "{types}");
    assert!(types.contains("::honig::checked_num_impls!(Rank, u8, usize);"), "{types}");
    assert!(!counts("Unbounded") && !counts("Signed") && !counts("Wide"), "{types}");
}

/// A `default` response carries a status enum of the registered codes that no other response declares: a status that
/// a client would decode as another variant has no value.
#[test]
fn a_default_status_leaves_out_the_declared_codes() {
    let ok = json!({"description": "ok"});
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "responses": {"200": ok, "404": ok, "5XX": ok, "default": ok}}}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let (ops, server) = (common::file(&files, "operations.rs"), common::file(&files, "server.rs"));
    assert!(!server.contains("| ops::a::Response::Default"), "two status types in one arm: {server}");
    let ops = common::squash(ops);
    assert!(ops.contains("constDECLARED:&'static[u16]=&[200,404];"), "{ops}");
    assert!(ops.contains("constDECLARED_CLASSES:&'static[u16]=&[5];"), "{ops}");
}

/// An `OAuth` helper of the client takes the scope enum of its scheme: a scope that the description does not list does
/// not compile.
#[test]
fn an_oauth_helper_takes_the_scopes_of_its_scheme() {
    let flows = json!({"clientCredentials": {"tokenUrl": "https://id.example/token", "scopes": {"read": "r"}}});
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "security": [{"app": ["read"]}],
            "responses": {"204": {"description": "ok"}}}}}),
        &json!({"securitySchemes": {"app": {"type": "oauth2", "flows": flows}}}),
    );
    let client = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "client.rs",
    ));
    assert!(client.contains("app:&::honig::OAuthClient,scopes:&[ops::AppScope]"), "{client}");
}

/// A `Params` has `new` accepting what is required, except a lone query value; `Default` only when that is nothing.
#[test]
fn params_have_new_and_default_only_without_arguments() {
    let ops = without_builders(&operations());
    let module = |op: &str| op_module(&ops, op);
    let has_default = |op: &str| module(op).contains("::honig::default_from_new!(Params)");
    for op in ["a", "c", "d", "e", "f"] {
        assert!(module(op).contains("fn new("), "{op} has new: {ops}");
        assert!(!module(op).contains("Default)]\n    pub struct Params"), "{op} derives no Default: {ops}");
    }
    assert!(module("a").contains("pub const fn new() -> Self"), "one optional parameter: {ops}");
    assert!(has_default("a"), "new() without arguments is Default: {ops}");
    assert!(!module("b").contains("fn new("), "a lone required query value goes by name: {ops}");
    assert!(!has_default("b"), "{ops}");
    assert!(module("c").contains("pub const fn new() -> Self"), "an optional body starts at None: {ops}");
    assert!(module("d").contains("pub const fn new(body: "), "a required body is an argument: {ops}");
    assert!(module("e").contains("pub const fn new(body: "), "a body with two media types too: {ops}");
}

/// A client call accepts a lone required value itself only when it is a path parameter: a lone query or header value
/// goes by name, so a description that makes another value of its type required instead fails to compile.
#[test]
fn only_a_lone_path_value_is_a_bare_argument() {
    let param = |name: &str, location: &str| json!({"name": name, "in": location, "required": true, "schema": {"type": "integer"}});
    let doc = common::spec(
        "3.2.0",
        &json!({
            "/a/{id}": {"get": {"operationId": "a", "parameters": [param("id", "path")],
                "responses": {"204": {"description": "ok"}}}},
            "/b": {"get": {"operationId": "b", "parameters": [param("limit", "query")],
                "responses": {"204": {"description": "ok"}}}},
            "/c": {"get": {"operationId": "c", "parameters": [param("X-Limit", "header")],
                "responses": {"204": {"description": "ok"}}}}
        }),
        &json!({}),
    );
    let ops = without_builders(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "operations.rs",
    ));
    assert!(op_module(&ops, "a").contains("::honig::value_arg!(i64;);"), "{ops}");
    for op in ["b", "c"] {
        assert!(!op_module(&ops, op).contains("value_arg!"), "{op}: {ops}");
        assert!(!op_module(&ops, op).contains("fn new("), "{op}: {ops}");
    }
}

/// A string with a `pattern` is always a checked newtype. The description uses `pattern`. So generated code needs the
/// `pattern` feature of `honig`.
#[test]
fn pattern_strings_are_always_checked_newtypes() {
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {"Team": {"type": "object", "properties": {"slug": {"type": "string", "pattern": "^[a-z]+$"}}}}}),
    );
    let g = common::generate(&doc, &[], &crate::emit::Options::default()).expect("generates");
    let types = common::file(&g.files, "types.rs");
    assert!(types.contains("pub struct TeamSlug(pub(super) String);"), "{types}");
    assert!(types.contains("impl TryFrom<String> for TeamSlug"), "{types}");
    assert!(g.runtime_features.contains(&crate::settings::PATTERN), "{:?}", g.runtime_features);
    // No `pattern`: no `pattern` feature.
    let plain = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Team": {"type": "string"}}}));
    let g = common::generate(&plain, &[], &crate::emit::Options::default()).expect("generates");
    assert!(!g.runtime_features.contains(&crate::settings::PATTERN), "{:?}", g.runtime_features);
    assert!(!g.files.iter().any(|(_, t)| t.contains("pattern_matches")), "no pattern checks");
}

/// Only a client of an `authorizationCode` flow needs `pkce` and with it `sha2`. Other flows and the server do not.
#[test]
fn the_authorization_code_client_alone_turns_on_pkce() {
    let flows = |flow: &str, urls: serde_json::Value| {
        common::spec(
            "3.1.0",
            &json!({}),
            &json!({"securitySchemes": {"shop_auth": {"type": "oauth2", "flows": {flow: urls}}}}),
        )
    };
    let code = flows(
        "authorizationCode",
        json!({"authorizationUrl": "https://shop.example/auth", "tokenUrl": "https://shop.example/token", "scopes": {}}),
    );
    let features = |doc: &serde_json::Value, opts: &crate::emit::Options| {
        common::generate(doc, &[], opts).expect("generates").runtime_features
    };
    let both = crate::emit::Options::default();
    let server = crate::emit::Options { client: None, ..crate::emit::Options::default() };
    assert!(features(&code, &both).contains(&crate::settings::PKCE));
    assert!(!features(&code, &server).contains(&crate::settings::PKCE));
    let credentials = flows("clientCredentials", json!({"tokenUrl": "https://shop.example/token", "scopes": {}}));
    assert!(!features(&credentials, &both).contains(&crate::settings::PKCE));
}

/// A client of any `OAuth` 2.0 flow, or of discovery alone, turns on `base64`, which Honig's `OAuth` helpers need.
#[test]
fn each_oauth_flow_alone_turns_on_base64() {
    let urls = json!({"tokenUrl": "https://shop.example/token", "authorizationUrl": "https://shop.example/auth",
        "deviceAuthorizationUrl": "https://shop.example/device", "scopes": {}});
    let schemes = ["clientCredentials", "password", "authorizationCode", "implicit", "deviceAuthorization"]
        .map(|flow| json!({"type": "oauth2", "flows": {flow: urls}}))
        .into_iter()
        .chain([json!({"type": "openIdConnect", "openIdConnectUrl": "https://shop.example/.well-known/openid-configuration"})]);
    for scheme in schemes {
        let doc = common::spec("3.2.0", &json!({}), &json!({"securitySchemes": {"auth": scheme}}));
        let g = common::generate(&doc, &[], &crate::emit::Options::default()).expect("generates");
        assert!(g.runtime_features.contains(&crate::settings::BASE64), "{scheme}: {:?}", g.runtime_features);
    }
}

/// Any one deprecated item allows `deprecated` in the module: a schema, a scheme, an operation, a parameter or a
/// response header.
#[test]
fn one_deprecated_item_allows_deprecated() {
    let op = |op: serde_json::Value| json!({"/a": {"get": op}});
    let ok = json!({"200": {"description": "ok"}});
    let docs = [
        common::spec(
            "3.2.0",
            &json!({}),
            &json!({"securitySchemes": {"k": {"type": "apiKey", "in": "header", "name": "K", "deprecated": true}}}),
        ),
        common::spec("3.2.0", &op(json!({"operationId": "a", "deprecated": true, "responses": ok})), &json!({})),
        common::spec(
            "3.2.0",
            &op(json!({"operationId": "a", "responses": ok,
            "parameters": [{"name": "q", "in": "query", "deprecated": true, "schema": {"type": "string"}}]})),
            &json!({}),
        ),
        common::spec(
            "3.2.0",
            &op(json!({"operationId": "a", "responses": {"200": {"description": "ok",
            "headers": {"X-Old": {"deprecated": true, "schema": {"type": "string"}}}}}})),
            &json!({}),
        ),
    ];
    for (i, doc) in docs.iter().enumerate() {
        let files = common::generate(doc, &[], &crate::emit::Options::default()).unwrap().files;
        let root = common::squash(common::file(&files, "mod.rs"));
        assert!(root.contains("#![allow(deprecated"), "{i}: {root}");
    }
}

/// An operation with an `If-None-Match` parameter and no `304` gets `NotModified` with the validators of its success.
/// The client refuses a `304` to a request that sent no condition.
#[test]
fn an_undeclared_not_modified_is_a_response() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a",
            "parameters": [{"name": "If-None-Match", "in": "header", "schema": {"type": "string"}}],
            "responses": {"200": {"description": "ok", "headers": {
                "ETag": {"required": true, "schema": {"type": "string"}},
                "X-Rev": {"schema": {"type": "string"}}}}}}}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let ops = common::squash(common::file(&files, "operations.rs"));
    assert!(ops.contains("NotModified{etag:Option<String>}"), "the validators of the success, optional: {ops}");
    let client = common::squash(common::file(&files, "client.rs"));
    assert!(client.contains(r#"letconditional=req.headers().contains_key("If-None-Match");"#), "{client}");
    assert!(client.contains("if!conditional&&resp.status()==::honig::http::StatusCode::NOT_MODIFIED"), "{client}");
    assert!(!client.contains("ClientError::NotModified"), "{client}");
}

/// An operation that sends `If-None-Match` and declares `304`, or the `3XX` range, decodes it as declared: no
/// `NotModified` of its own.
#[test]
fn a_declared_not_modified_is_decoded_as_declared() {
    for status in ["304", "3XX"] {
        let doc = common::spec(
            "3.1.0",
            &json!({"/a": {"get": {"operationId": "a",
                "parameters": [{"name": "If-None-Match", "in": "header", "schema": {"type": "string"}}],
                "responses": {"200": {"description": "ok"}, status: {"description": "same"}}}}}),
            &json!({}),
        );
        let ops = common::generated(&doc, "operations.rs");
        assert!(!ops.contains("the copy that the request names is current"), "{status}: {ops}");
    }
}

/// A client or a server for some operations lists each by its `operationId`, exactly as the description writes it. Two
/// ids that make one generated name (`DeleteWebhook`, `deleteWebhook`) select one operation each, and a generated name
/// or a snake-case id selects nothing: it fails like any id that no operation has.
/// The request of an operation that declares the `Idempotency-Key` header, in any case, carries the mark that lets a
/// retry send it again. Another operation's does not.
#[test]
fn a_declared_idempotency_key_marks_the_request() {
    let ok = json!({"204": {"description": "ok"}});
    let key = |name: &str| json!([{"name": name, "in": "header", "schema": {"type": "string"}}]);
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders": {"post": {"operationId": "placeOrder", "parameters": key("Idempotency-Key"), "responses": ok}},
            "/refunds": {"post": {"operationId": "refundOrder", "parameters": key("idempotency-key"), "responses": ok}},
            "/carts": {"post": {"operationId": "createCart", "parameters": key("X-Request-Id"), "responses": ok}}}),
        &json!({}),
    );
    let ops =
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "operations.rs")
            .to_owned();
    let marked =
        ["place_order", "refund_order", "create_cart"].map(|op| op_module(&ops, op).contains("DeclaresIdempotencyKey"));
    assert_eq!(marked, [true, true, false]);
}

#[test]
fn an_operation_is_listed_by_its_id_only() {
    let ok = json!({"204": {"description": "ok"}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/a": {"delete": {"operationId": "DeleteWebhook", "responses": ok}},
            "/b": {"delete": {"operationId": "deleteWebhook", "responses": ok}},
            "/c": {"get": {"operationId": "fetchC", "responses": ok}}}),
        &json!({}),
    );
    let generate = |names: &[&str]| {
        let opts = crate::emit::Options {
            operations: Some(crate::settings::Selection {
                ids: names.iter().map(|n| (*n).to_owned()).collect(),
                ..crate::settings::Selection::default()
            }),
            ..crate::emit::Options::default()
        };
        common::generate(&doc, &[], &opts)
    };
    let listed = |names: &[&str]| {
        let client = common::file(&generate(names).unwrap().files, "client.rs").to_owned();
        ["delete_webhook(", "delete_webhook2(", "fetch_c("].map(|f| client.contains(&format!("pub async fn {f}")))
    };
    assert_eq!(listed(&["DeleteWebhook"]), [true, false, false]);
    assert_eq!(listed(&["deleteWebhook"]), [false, true, false], "the other case is another operation");
    assert_eq!(listed(&["fetchC"]), [false, false, true]);
    for name in ["fetch_c", "delete_webhook", "FetchC"] {
        let errors = generate(&[name]).unwrap_err().0;
        assert!(errors.iter().any(|d| d.message.contains(&format!("`{name}`"))), "{name}: {errors:#?}");
    }
}

/// An operation without a tag and without an `operationId` gets a warning that names both: neither `tags` nor `ids`
/// can select it.
#[test]
fn an_operation_without_tag_or_id_cannot_be_selected() {
    let ok = json!({"204": {"description": "ok"}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders": {"get": {"operationId": "listOrders", "tags": ["orders"], "responses": ok}},
            "/health": {"get": {"responses": ok}}}),
        &json!({}),
    );
    let selection =
        crate::settings::Selection { tags: vec!["orders".to_owned()], ..crate::settings::Selection::default() };
    let opts = crate::emit::Options { operations: Some(selection), ..crate::emit::Options::default() };
    let warnings = common::generate(&doc, &[], &opts).unwrap().diagnostics.0;
    let messages: Vec<(&str, &str)> = warnings.iter().map(|d| (d.pointer.as_str(), d.message.as_str())).collect();
    let message = "this operation has no tag and no `operationId`, so `operations` cannot select it. Give it a tag";
    assert_eq!(messages, [("/paths/~1health/get", message)]);
}

/// The `tags` of `operations` select an operation by its first tag only, so two modules that list different tags never
/// both serve one operation. `ids` adds to them. A tag that is no operation's first tag fails, and an operation without
/// a tag that `ids` does not list gets a warning: no tag can select it.
#[test]
fn tags_select_an_operation_by_its_first_tag() {
    let ok = json!({"204": {"description": "ok"}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders": {"get": {"operationId": "listOrders", "tags": ["orders", "customers"], "responses": ok}},
            "/customers": {"get": {"operationId": "listCustomers", "tags": ["customers"], "responses": ok}},
            "/health": {"get": {"operationId": "health", "responses": ok}}}),
        &json!({}),
    );
    let generate = |tags: &[&str], ids: &[&str]| {
        let strings = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        let selection = crate::settings::Selection { ids: strings(ids), tags: strings(tags) };
        let opts = crate::emit::Options { operations: Some(selection), ..crate::emit::Options::default() };
        common::generate(&doc, &[], &opts)
    };
    let selected = |tags: &[&str], ids: &[&str]| {
        let generated = generate(tags, ids).unwrap();
        let client = common::file(&generated.files, "client.rs").to_owned();
        let warnings: Vec<String> = generated.diagnostics.0.iter().map(|d| d.pointer.to_string()).collect();
        let functions = ["list_orders(", "list_customers(", "health("];
        (functions.map(|f| client.contains(&format!("pub async fn {f}"))), warnings)
    };
    let health = vec!["/paths/~1health/get".to_owned()];
    assert_eq!(selected(&["customers"], &[]), ([false, true, false], health.clone()), "second tag");
    assert_eq!(selected(&["orders"], &[]), ([true, false, false], health), "first tag");
    assert_eq!(selected(&["orders"], &["health"]), ([true, false, true], vec![]), "union");
    assert_eq!(selected(&[], &["health"]), ([false, false, true], vec![]), "no tag listed: no warning");
    let errors =
        |tags: &[&str]| -> Vec<String> { generate(tags, &[]).unwrap_err().0.into_iter().map(|d| d.message).collect() };
    let missing = "is the first tag of no operation: check `tags` in `operations`";
    assert_eq!(errors(&["billing"]), [format!("`billing` {missing}")]);
}

/// A tag nested deeper than 16 parents is left out, and a parent shows only for a descendant that shows.
#[test]
fn a_tag_too_deep_is_left_out() {
    let mut doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "tags": ["t20"], "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let tags: Vec<serde_json::Value> = (0..=20)
        .map(|i| {
            if i == 0 {
                json!({"name": "t0"})
            } else {
                json!({"name": format!("t{i}"), "parent": format!("t{}", i - 1)})
            }
        })
        .collect();
    doc["tags"] = serde_json::Value::Array(tags);
    let ops = common::generated(&doc, "operations.rs");
    assert!(!ops.contains("pub mod tags"), "{ops}");
}

/// The string formats of a description turn on `honig` features that check them, and nothing else: `idn` for mail
/// addresses and host names (typed or not), `pattern` for `regex` without a library, `jiff` for `time` with jiff dates.
#[test]
fn formats_turn_on_the_features_that_check_them() {
    let features = |schema: serde_json::Value, libs: crate::settings::FormatLibs| {
        let doc = common::spec("3.1.0", &json!({}), &json!({"schemas": {"S": schema}}));
        let mut opts = crate::emit::Options::default();
        opts.rust.libs = libs;
        let g = common::generate(&doc, &[], &opts).expect("generates");
        assert!(
            g.runtime_features.iter().all(|f| crate::settings::FEATURES.iter().any(|(k, _)| k == f)),
            "{:?}",
            g.runtime_features
        );
        g.runtime_features
    };
    let none = crate::settings::FormatLibs::default;
    let has = |schema: serde_json::Value, f: &str| features(schema, none()).contains(&f);
    assert!(has(json!({"type": "string", "format": "email"}), crate::settings::IDN));
    assert!(has(json!({"format": "hostname"}), crate::settings::IDN), "a format without `type` is checked at run time");
    assert!(!has(json!({"type": "object", "properties": {"format": {"type": "string"}}}), crate::settings::IDN));
    assert!(has(json!({"type": "string", "format": "regex"}), crate::settings::PATTERN));
    // A type feature is yours: the code builds with or without it.
    let jiff = crate::settings::FormatLibs { jiff: true, ..none() };
    assert!(!features(json!({"type": "string", "format": "time"}), jiff).contains(&crate::settings::JIFF));
}

/// A server under a base path keeps one table of routes: the trie that `route` walks with the path or its rest.
#[test]
fn a_server_keeps_one_route_table() {
    let mut doc = common::spec(
        "3.2.0",
        &json!({"/products": {"get": {"responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    doc["servers"] = json!([{"url": "/api"}]);
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let server = common::file(&files, "server.rs");
    assert!(server.contains("static ROUTES"), "{server}");
    assert!(!server.contains("\"/api/products\""), "{server}");
}

/// A tag with a `parent` is a module of its own, and a server URL that is a path is the base path of the server. A path
/// variable that no parameter declares and a `parent` that is no tag are errors: `generate` fails at their pointers.
#[test]
#[expect(clippy::literal_string_with_formatting_args, reason = "path templates of the description")]
fn child_tags_and_relative_servers() {
    let y = json!([{"name": "y", "in": "path", "required": true, "schema": {"type": "string"}}]);
    let with = |path: &str, parent: &str| {
        let mut doc = common::spec(
            "3.2.0",
            &json!({path: {"get": {"operationId": "a", "tags": ["child"], "parameters": y,
                "responses": {"204": {"description": "ok"}}}}}),
            &json!({}),
        );
        doc["tags"] = json!([{"name": "root"}, {"name": "child", "parent": parent}]);
        doc["servers"] = json!([{"url": "/v1"}, {"url": "v2"}]);
        doc
    };
    let files = common::generate(&with("/a/{y}", "root"), &[], &crate::emit::Options::default()).unwrap().files;
    let (server, ops) = (common::file(&files, "server.rs"), common::file(&files, "operations.rs"));
    assert!(server.contains(r#"static BASE_PATHS: &[&str] = &["/v1"];"#), "{server}");
    assert!(ops.contains("pub mod child"), "{ops}");
    for (name, doc, pointer) in [
        ("shape-undeclared-variable", with("/a/{x}/{y}", "root"), "/paths/~1a~1{x}~1{y}/get"),
        ("shape-missing-parent", with("/a/{y}", "missing"), "/tags/1/parent"),
    ] {
        let err = common::generate(&doc, &[], &crate::emit::Options::default()).expect_err(name);
        assert!(err.iter().any(|d| d.pointer.as_str() == pointer), "{name}: {:#?}", err.0);
    }
}

/// A header parameter other than `Range` leaves ranges to the server: only a `Range` parameter of its own handles them.
#[test]
fn another_header_leaves_ranges_to_the_server() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "parameters": [{"name": "X-Trace", "in": "header", "schema": {"type": "string"}}],
            "responses": {"200": {"description": "ok", "content": {"application/octet-stream": {"schema": {"type": "string", "format": "binary"}}}}}}}}),
        &json!({}),
    );
    let server =
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "server.rs")
            .to_owned();
    assert!(server.contains("ranges: true"), "{server}");
}

/// An `http` scheme other than basic or bearer keeps its spelling: a server may compare `Token` case-sensitively.
#[test]
fn another_http_scheme_keeps_its_spelling() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders": {"get": {
            "operationId": "listOrders",
            "security": [{"shop_token": []}],
            "responses": {"204": {"description": "OK"}}
        }}}),
        &json!({"securitySchemes": {"shop_token": {"type": "http", "scheme": "Token"}}}),
    );
    let ops = common::generated(&doc, "operations.rs");
    assert!(ops.contains(r#"Scheme::Http("shop_token", "Token")"#), "{ops}");
}

/// A required header of an error response is one that the server's own refusals cannot carry: a warning says so.
#[test]
fn a_required_error_header_is_warned_about() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders": {"get": {
            "operationId": "listOrders",
            "responses": {
                "204": {"description": "OK"},
                "default": {"description": "Error", "headers": {
                    "Shop-Version": {"required": true, "schema": {"type": "string"}},
                    "Shop-Hint": {"schema": {"type": "string"}}
                }}
            }
        }}}),
        &json!({}),
    );
    let g = common::generate(&doc, &[], &crate::emit::Options::default()).expect("generates");
    let pointers: Vec<&str> =
        g.diagnostics.iter().filter(|d| d.message.contains("tower layer")).map(|d| d.pointer.as_str()).collect();
    assert_eq!(pointers, ["/paths/~1orders/get/responses/default/headers/Shop-Version"]);
}

/// A binary that calls the API gets `Params::new` and `api::Client` as a library does. One that only serves it gets
/// no `Params::new`. In both the unused constructors are no dead code warning.
#[test]
fn a_binary_with_a_client_gets_the_constructors() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders/{id}": {"get": {
            "operationId": "getOrder",
            "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}}],
            "responses": {"200": {"description": "OK", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}}}
        }}}),
        &json!({"schemas": {"Order": {"type": "object", "required": ["id"], "properties": {"id": {"type": "integer"}}}}}),
    );
    let opts = |client: bool| crate::emit::Options {
        client: client.then(ClientSettings::default),
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let files = common::generate(&doc, &[], &opts(true)).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(ops.contains("pub(crate) fn new(id: impl Into<i64>) -> Self"), "{ops}");
    assert!(common::squash(ops).contains("#![allow(dead_code"), "{ops}");
    assert!(common::file(&files, "mod.rs").contains("pub(crate) use client::{Client, Credentials};"));
    // `types::Order::new` too: a binary may decode every order and build none.
    assert!(common::squash(common::file(&files, "types.rs")).contains("#![allow(dead_code"));
    let files = common::generate(&doc, &[], &opts(false)).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(!ops.contains("fn new("), "{ops}");
    // A handler may build only some of the responses of its operation.
    assert!(common::squash(ops).contains("#![allow(dead_code"), "{ops}");
}

/// A binary that serves the API: an operation with a choice of media types, more required parameters than clippy
/// allows, one security requirement, and a type with more required properties than clippy allows and an example that
/// `tests.rs` decodes.
fn wide_binary(test: &str, client: bool) -> Vec<(String, String)> {
    // Each value an enum of its own: no two can swap, so `new` accepts them all.
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let params: Vec<serde_json::Value> = names
        .iter()
        .map(|n| json!({"name": n, "in": "path", "required": true, "schema": {"type": "string", "enum": ["x", "y"]}}))
        .collect();
    let properties: serde_json::Map<String, serde_json::Value> =
        names.iter().map(|n| ((*n).to_owned(), json!({"type": "string", "enum": ["x", "y"]}))).collect();
    let example: serde_json::Map<String, serde_json::Value> =
        names.iter().map(|n| ((*n).to_owned(), json!("x"))).collect();
    let mut doc = common::spec(
        "3.1.0",
        &json!({"/wide/{a}/{b}/{c}/{d}/{e}/{f}/{g}/{h}": {"get": {
            "operationId": "wide",
            "security": [{"key": []}],
            "parameters": params,
            "responses": {"200": {"description": "ok", "content": {
                "application/json": {"schema": {"$ref": "#/components/schemas/Wide"}},
                "application/xml": {"schema": {"$ref": "#/components/schemas/Wide"}},
            }}},
        }}}),
        &json!({
            "schemas": {"Wide": {"type": "object", "required": names, "properties": properties, "example": example}},
            "securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Key"}},
        }),
    );
    doc["info"]["title"] = json!(test);
    let opts = crate::emit::Options {
        client: client.then(ClientSettings::default),
        tests: true,
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let files = common::generate(&doc, &[], &opts).unwrap().files;
    common::file(&files, "tests.rs");
    files
}

/// The `#![allow]`s that every generated file needs sit once in `mod.rs` and apply to its children.
#[test]
fn the_module_allows_once() {
    let files = wide_binary("shape-allow-once", true);
    let holders: Vec<&str> =
        files.iter().filter(|(_, t)| t.contains("missing_docs")).map(|(f, _)| f.as_str()).collect();
    assert_eq!(holders, ["mod.rs"]);
}

/// The builders of an operation import `types` only for a type it uses, not for a parameter whose name spells
/// `types ::`.
#[test]
fn builders_import_types_by_the_types_they_use() {
    let query = json!({"name": "types ::list", "in": "query", "schema": {"type": "string"}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/a": {"get": {"operationId": "a", "parameters": [query], "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let operations = common::generated(&doc, "operations.rs");
    assert!(operations.contains("pub mod builders"), "{operations}");
    assert!(!operations.contains("use super::types;"), "{operations}");
}

/// An `anyOf` of objects that tie loses nothing, so it gets no warning. Beside a branch of another kind it is still an
/// enum that keeps one of them, and the warning stays.
#[test]
fn only_an_any_of_that_loses_a_branch_warns_of_a_tie() {
    let object =
        |extra: &str| json!({"type": "object", "properties": {"sku": {"type": "string"}, extra: {"type": "string"}}});
    let warned = |branches: serde_json::Value| {
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Listing": {"anyOf": branches}}}));
        common::build(&doc, &[]).1.iter().any(|m| m.contains("can match both"))
    };
    assert!(!warned(json!([object("color"), object("price")])));
    assert!(warned(json!([object("color"), object("price"), {"type": "string"}])));
}

/// A server decodes a request body as `Incoming`, a client a response with its status.
#[test]
fn a_request_decodes_as_incoming() {
    let body = json!({"required": true, "content": {"application/json": {"schema": {"type": "object"}}}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/a": {"post": {"operationId": "a", "requestBody": body, "responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": {"type": "object"}}}}}}}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(ops.contains("json_decode(Incoming, &body)"), "{ops}");
    assert!(ops.contains("json_decode(Some(status), &body)"), "{ops}");
}

/// Only a body that holds a float is checked for a float JSON cannot write. Any other skips that walk.
#[test]
fn only_a_body_with_a_float_checks_it_is_finite() {
    let returns = |id: &str, schema: serde_json::Value| {
        json!({"get": {"operationId": id, "responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": schema}}}}}})
    };
    let paths = json!({
        "/count": returns("count", json!({"type": "integer"})),
        "/price": returns("price", json!({"type": "object", "properties": {"amount": {"type": "number"}}})),
    });
    let files = common::generate(&common::spec("3.1.0", &paths, &json!({})), &[], &crate::emit::Options::default())
        .unwrap()
        .files;
    let server = common::file(&files, "operations.rs");
    assert_eq!(server.matches("json_encode(").count(), 1, "{server}");
    assert_eq!(server.matches("json_encode_unchecked(").count(), 1, "{server}");
}

/// A crate that denies `clippy::allow_attributes` accepts the generated code: every `#[allow]` is an inner `#![allow]`,
/// which that lint leaves alone. `new` allows its many arguments inside its body, not with an `#[expect]` that a crate
/// with a higher `too-many-arguments-threshold` would leave unfulfilled.
#[test]
fn a_binary_gets_no_outer_allow() {
    // A client binary gets `Params::new` too.
    for (test, client, name) in
        [("shape-outer-allow", false, "types.rs"), ("shape-outer-allow-client", true, "operations.rs")]
    {
        let files = wide_binary(test, client);
        for (file, text) in &files {
            let outer: Vec<&str> = text.lines().filter(|l| l.trim_start().starts_with("#[allow(")).collect();
            assert!(outer.is_empty(), "{file}: {outer:?}");
            assert!(!text.contains("#[expect("), "{file}: {text}");
        }
        let text = common::file(&files, name);
        let compact = common::squash(text);
        assert!(compact.contains("->Self{#![allow(clippy::too_many_arguments"), "{name}: {text}");
    }
}

/// A binary without a client or a server refers to none of the operations, nor their `SECURITY_<n>`: the file allows
/// that dead code once and no constant carries an `#[allow]` of its own.
#[test]
fn a_binary_without_halves_allows_dead_code_once() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/a": {"get": {"operationId": "a", "security": [{"key": []}], "responses": {"204": {"description": "ok"}}}}}),
        &json!({"securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Key"}}}),
    );
    let opts = crate::emit::Options {
        client: None,
        server: None,
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let files = common::generate(&doc, &[], &opts).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(ops.contains("const SECURITY_0"), "{ops}");
    assert!(!ops.contains("#[allow("), "{ops}");
    assert!(common::squash(ops).contains("#![allow(dead_code"), "{ops}");
}

/// A `text/plain` error body does not accept the server's `problem+json`: the generated `Api` requires
/// `error_response`, and `generate` reports nothing.
#[test]
fn a_text_error_body_requires_error_response() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders/{id}": {"delete": {
            "operationId": "deleteOrder",
            "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}}],
            "responses": {
                "204": {"description": "Deleted"},
                "404": {"description": "Not found", "content": {"text/plain": {"schema": {"type": "string"}}}}
            }
        }}}),
        &json!({}),
    );
    let g = common::generate(&doc, &[], &crate::emit::Options::default()).expect("generates");
    assert!(g.diagnostics.is_empty(), "{:?}", g.diagnostics);
    let server = common::squash(common::file(&g.files, "server.rs"));
    assert!(server.contains("fnerror_response(rejection:RejectedRequest)->::honig::Response;"), "{server}");
}

/// A response sends the `http` constant of its status, or the code checked when it is sent when no constant names it.
#[test]
fn responses_send_their_status_code() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders": {"post": {
            "operationId": "createOrder",
            "responses": {"201": {"description": "created"}, "299": {"description": "queued for review"}},
        }}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let operations = common::squash(common::file(&files, "operations.rs"));
    assert!(operations.contains("Self::Created=>new_response(http::StatusCode::CREATED),"), "{operations}");
    assert!(operations.contains("Self::Status299=>new_response(status_of(299))"), "{operations}");
}

/// Each operation sets the name of its span by the HTTP server conventions of OpenTelemetry. The `tracing`
/// feature of Honig opens it. So generated code never refers to `tracing`.
#[test]
fn operations_carry_their_otel_span_name() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/products/{productId}": {"get": {
            "operationId": "getProduct",
            "parameters": [{"name": "productId", "in": "path", "required": true, "schema": {"type": "integer"}}],
            "responses": {"204": {"description": "ok"}},
        }}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let server = common::file(&files, "server.rs");
    let operations = common::squash(common::file(&files, "operations.rs"));
    assert!(
        operations.contains(r#"pubconstMETHOD:&str="GET";pubconstPATH:&str="/products/{productId}";"#),
        "{operations}"
    );
    // `op!` joins the span from those consts when the crate builds.
    assert!(common::squash(server).contains("::honig::op!(ops::get_product)"), "{server}");
    // The span itself is Honig's `tracing` feature: generated code never refers to `tracing`.
    assert!(!server.contains("tracing"), "{server}");
}

/// `Params::new` accepts path parameters in URL order and a required body.
/// `Params` and `Response` have one name each: the operation's module path.
#[test]
fn params_new_and_one_name_per_type() {
    let doc = common::spec(
        "3.1.0",
        &json!({
            "/orgs/{org}/repos/{repo}": {"get": {
                "operationId": "getRepo",
                // Declared out of URL order on purpose.
                "parameters": [
                    {"name": "repo", "in": "path", "required": true, "schema": {"type": "integer"}},
                    {"name": "org", "in": "path", "required": true, "schema": {"type": "string"}},
                    {"name": "page", "in": "query", "schema": {"type": "integer"}},
                ],
                "responses": {"204": {"description": "ok"}},
            }},
            "/a": {"get": {"operationId": "list", "responses": {"204": {"description": "ok"}}}},
            "/b": {"get": {"operationId": "listResponse", "responses": {"204": {"description": "ok"}}}},
            "/c": {"get": {
                "operationId": "sorted",
                "parameters": [{"name": "sort", "in": "query", "schema": {"type": "string", "default": "asc"}}],
                "responses": {"204": {"description": "ok"}},
            }},
        }),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(ops.contains("pub fn new(org: impl Into<String>, repo: impl Into<i64>) -> Self"), "{ops}");
    // A string default is built at run time (`to_owned`). So that `new` cannot be `const`.
    assert!(op_module(ops, "sorted").contains("    pub fn new() -> Self"), "{ops}");
    assert!(!ops.contains("Params as "), "no short aliases: {ops}");
    let server = common::file(&files, "server.rs");
    assert!(server.contains("req: ops::get_repo::Request"), "{server}");
    // One import keeps each signature short enough to stay on one line.
    assert!(
        server.contains(") -> impl Future<Output = Result<ops::get_repo::Response, ApiError>> + Send;"),
        "{server}"
    );
    // `list` has no parameter and no body: its handler gets `()` as `req.params`.
    assert!(ops.contains("pub type Request = ::honig::HandlerRequest<(), (), super::Operation>;"), "{ops}");
}

/// `new` accepts exactly the required properties without a spec default; the rest start empty or at that default.
#[test]
fn structs_have_new_with_their_required_properties() {
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {
            "Product": {
                "type": "object",
                "required": ["name", "id"],
                "properties": {
                    "id": {"type": "integer"},
                    "name": {"type": "string"},
                    "tag": {"type": "string"},
                    "note": {"type": ["string", "null"]},
                },
                "additionalProperties": {"type": "string"},
            },
            "Page": {"type": "object", "properties": {"size": {"type": "integer", "default": 10}}},
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let flat = common::squash(&types);
    // Document order and not `required` order.
    assert!(flat.contains("pubfnnew(id:implInto<i64>,name:implInto<String>)->Self"), "{types}");
    assert!(flat.contains("tag:None,note:::honig::Nullable::Absent"), "{types}");
    assert!(flat.contains("additional_properties:std::collections::BTreeMap::new()"), "{types}");
    // A spec default is filled by its function: `const` for a number literal.
    assert!(flat.contains("pubconstfnnew()->Self{Self{size:Self::default_size()}}"), "{types}");
    assert!(flat.contains("pubconstfndefault_size()->i64{10i64}"), "{types}");
}

/// Generated code keeps some names for itself. Each of these gets a number: a parameter named `body` next to the
/// request body, a response header named `status` next to the status and an operation named like a generated module.
#[test]
fn names_the_generated_code_keeps_get_a_number() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/send": {"post": {
            "operationId": "client",
            "parameters": [{"name": "body", "in": "query", "required": true, "schema": {"type": "string"}}],
            "requestBody": {"content": {"application/json": {"schema": {"type": "string"}}}},
            "responses": {"default": {
                "description": "any",
                "headers": {"status": {"schema": {"type": "integer"}}},
            }},
        }}}),
        &json!({}),
    );
    let ops = common::generated(&doc, "operations.rs");
    assert!(ops.contains("pub mod client2 {"), "operation module: {ops}");
    assert!(ops.contains("pub body2: String"), "query parameter: {ops}");
    assert!(ops.contains("status2:"), "response header: {ops}");
}

/// The server answers `Range` itself only on a `GET` of a binary body whose operation leaves ranges to it: one that
/// declares its own `206` or `Range` parameter answers them in its handler.
#[test]
fn the_server_answers_ranges_only_for_binary_gets_that_leave_them_to_it() {
    let zip = json!({"200": {"description": "ok", "content": {"application/zip": {}}}});
    let range = json!([{"name": "Range", "in": "header", "schema": {"type": "string"}}]);
    let cases = [
        ("binary", json!({"get": {"operationId": "get", "responses": zip}}), true),
        (
            "json",
            json!({"get": {"operationId": "get", "responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": {"type": "string"}}}}}}}),
            false,
        ),
        ("put", json!({"put": {"operationId": "put", "responses": zip}}), false),
        (
            "own-206",
            json!({"get": {"operationId": "get", "responses": {"200": zip["200"].clone(),
            "206": {"description": "part", "content": {"application/zip": {}}}}}}),
            false,
        ),
        ("own-range", json!({"get": {"operationId": "get", "parameters": range, "responses": zip}}), false),
    ];
    for (name, item, ranges) in cases {
        let doc = common::spec("3.1.0", &json!({"/exports": item}), &json!({}));
        let server = common::generated(&doc, "server.rs");
        assert_eq!(server.contains("ranges: true"), ranges, "{name}: {server}");
    }
}

/// Every schema the description declares keeps its name, though another one has its shape: `PaymentMethod` and
/// `DeliverySpeed` are both `enum: [0, 1]`, and so are the inline `status` and `priority` of `Order`. Identical inline types in
/// one role (`status` of two operations) still share one type, named for what they share (`OkStatus`). A component
/// parameter's schema is named after its key, not after the first operation that uses it.
#[test]
fn a_named_schema_keeps_its_name_beside_an_identical_one() {
    let flag = json!({"type": "integer", "enum": [0, 1]});
    let path = |op: &str| {
        json!({"get": {"operationId": op,
            "parameters": [{"$ref": "#/components/parameters/OrderId"}],
            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {
                "type": "object", "properties": {"status": flag.clone(), "priority": flag.clone()}}}}}}}})
    };
    let doc = common::spec(
        "3.1.0",
        &json!({"/orders/{orderId}": path("getOrder"), "/orders/{orderId}/copy": path("getOrderCopy")}),
        &json!({
            "schemas": {"PaymentMethod": flag.clone(), "DeliverySpeed": flag.clone()},
            "parameters": {"OrderId": {"name": "orderId", "in": "path", "required": true,
                "schema": {"type": "string", "pattern": "^[a-z]{4}$"}}}
        }),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let aliases: Vec<&str> = types.lines().filter(|l| l.starts_with("pub type ")).collect();
    assert_eq!(
        aliases,
        [
            "pub type GetOrderCopyOk = GetOrderOk;",
            "pub type GetOrderCopyOkStatus = OkStatus;",
            "pub type GetOrderCopyOkPriority = OkPriority;",
        ]
    );
    for own in [
        "pub enum PaymentMethod",
        "pub enum DeliverySpeed",
        "pub enum OkStatus",
        "pub enum OkPriority",
        "pub struct OrderId(",
    ] {
        assert!(types.contains(own), "{own} in {types}");
    }
}

#[test]
fn a_body_of_your_own_type_is_left_to_it() {
    // A body whose `not` no Rust type judges: the generated code checks it, unless the schema is a type of yours.
    let generate = |rust_type: Option<&str>| {
        let mut note = json!({
            "type": "object",
            "properties": {"a": {"type": "string"}, "b": {"type": "string"}},
            "not": {"required": ["a", "b"]},
        });
        if let Some(path) = rust_type {
            note["x-rust-type"] = json!(path);
        }
        let note_ref = json!({"$ref": "#/components/schemas/Note"});
        let doc = common::spec(
            "3.1.0",
            &json!({
                // One JSON body: checked as sent.
                "/one": {"post": {
                    "operationId": "one",
                    "requestBody": {"content": {"application/json": {"schema": note_ref}}},
                    "responses": {"204": {"description": "ok"}},
                }},
                // A JSON body or a form: checked once decoded.
                "/two": {"post": {
                    "operationId": "two",
                    "requestBody": {"content": {
                        "application/json": {"schema": note_ref},
                        "application/x-www-form-urlencoded": {"schema": {"type": "object"}},
                    }},
                    "responses": {"204": {"description": "ok"}},
                }},
            }),
            &json!({"schemas": {"Note": note}}),
        );
        let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
        (common::file(&files, "types.rs").to_owned(), common::file(&files, "server.rs").to_owned())
    };
    // `Note` is a checked type: decoding it, whatever the media type, checks its `not`.
    let (types, _) = generate(None);
    assert!(
        types.contains("pub struct Note(pub(super) NoteProperties);") && types.contains("matches `not`"),
        "{types}"
    );
    let (types, _) = generate(Some("crate::Note"));
    assert!(!types.contains("matches `not`"), "{types}");
}

/// A response of a union of unions: each layer contains the two before it, so 2^40 paths reach the bottom. Its size is
/// found once per type.
#[test]
fn a_response_of_a_union_of_unions_is_sized_once_per_type() {
    let mut schemas = serde_json::Map::new();
    schemas.insert("U0".into(), json!({"type": "object", "required": ["a"], "properties": {"a": {"type": "integer"}}}));
    schemas.insert("U1".into(), json!({"type": "object", "required": ["b"], "properties": {"b": {"type": "string"}}}));
    for i in 2..40 {
        let r = |j: usize| json!({"$ref": format!("#/components/schemas/U{j}")});
        schemas.insert(format!("U{i}"), json!({"anyOf": [r(i - 1), r(i - 2)]}));
    }
    let fields: Vec<String> = (0..13).map(|i| format!("f{i}")).collect();
    let props: serde_json::Map<String, serde_json::Value> =
        fields.iter().map(|f| (f.clone(), json!({"type": "integer", "format": "int64"}))).collect();
    let body =
        |schema: serde_json::Value| json!({"description": "ok", "content": {"application/json": {"schema": schema}}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/u": {"get": {"operationId": "u", "responses": {
            "200": body(json!({"$ref": "#/components/schemas/U39"})),
            "201": body(json!({"type": "object", "required": fields, "properties": props})),
        }}}}),
        &json!({"schemas": schemas}),
    );
    let ops = common::generated(&doc, "operations.rs");
    assert!(ops.contains("Ok(types::U39)"), "{ops}");
}

/// A `$ref` beside an extension (`x-patch-strategy`) is the referenced type: an extension asserts nothing.
/// Properties named like keywords (`$ref`, `type`) are field names, not keywords.
#[test]
fn a_ref_beside_an_extension_or_keyword_names_is_typed() {
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {
            "Props": {"type": "object", "properties": {
                "$ref": {"type": "string"},
                "type": {"type": "string"},
                "items": {"type": "string"},
                "not": {"type": "string"},
                "strategy": {"$ref": "#/components/schemas/Strategy", "x-patch-strategy": "retainKeys"},
            }},
            "Strategy": {"type": "object", "properties": {"kind": {"type": "string", "maxLength": 9}}},
        }}),
    );
    let types = common::generated(&doc, "types.rs");
    assert!(
        types.contains("pub strategy: Option<Strategy>") && types.contains(r#"#[serde(rename = "$ref")]"#),
        "{types}"
    );
}

/// Every struct gets a builder, with a checked field or without: `builders` has a field for each required property and
/// `optional` a setter for each other one.
#[test]
fn every_struct_gets_a_builder() {
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {
            "Plain": {"type": "object", "required": ["name"], "properties": {
                "name": {"type": "string"}, "count": {"type": "integer"}, "kind": {"type": "string", "enum": ["a", "b"]},
            }},
            "Coded": {"type": "object", "properties": {"code": {"type": "string", "pattern": "^[A-Z]+$"}}},
            "Tagged": {"type": "object", "properties": {
                "tags": {"type": "array", "items": {"type": "string", "pattern": "^[a-z]+$"}},
            }},
        }}),
    );
    let types = common::generated(&doc, "types.rs");
    assert!(types.contains("pub struct Plain<Name: Into<String>> {"), "{types}");
    for name in ["Coded", "Tagged"] {
        assert!(types.contains(&format!("pub struct {name};")), "{name}: {types}");
    }
    assert!(
        types.contains("pub struct Coded(pub(super) Builder<super::Coded>);"),
        "a code that may not parse: {types}"
    );
    assert!(types.contains("pub struct Tagged(pub(super) super::Tagged);"), "a list of parsed tags: {types}");
}

/// The builder of a type grows by the same size with each required property.
#[test]
fn a_builder_is_linear_in_the_required_properties() {
    let size = |count: usize| {
        let names: Vec<String> = (0..count).map(|i| format!("bin{i:03}")).collect();
        let properties: serde_json::Map<String, serde_json::Value> =
            names.iter().map(|n| (n.clone(), json!({"type": "string"}))).collect();
        let shelf = json!({"type": "object", "required": names, "properties": properties});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Shelf": shelf}}));
        common::generated(&doc, "types.rs").len()
    };
    let (small, medium, large) = (size(50), size(100), size(200));
    assert!(large - medium < (medium - small) * 3, "{small}, {medium}, {large}");
}

/// An XML field states only what differs from an element of its own name: the rest comes from `XmlField::new`.
#[test]
fn an_xml_field_names_only_what_differs() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/b": {"get": {"operationId": "b", "responses": {"200": {"description": "ok",
            "content": {"application/xml": {"schema": {"$ref": "#/components/schemas/Candle"}}}}}}}}),
        &json!({"schemas": {"Candle": {"type": "object", "required": ["id"], "properties": {
            "id": {"type": "string", "xml": {"attribute": true}}, "title": {"type": "string"},
        }}}}),
    );
    let types = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(
        types.contains(r#"XmlField{placement:Placement::Attribute,required:true,..XmlField::new("id")}"#),
        "{types}"
    );
    assert!(types.contains(r#",XmlField::new("title")"#), "{types}");
}

/// A server operation states only what differs from `OperationSpec::new`: an operation without security, body or ranges is the
/// call alone.
#[test]
fn a_server_operation_names_only_what_differs() {
    let files = wide_binary("op-defaults", false);
    let server = common::squash(common::file(&files, "server.rs"));
    assert!(server.contains("staticWIDE_OP:OperationSpec=OperationSpec{security:"), "{server}");
    assert!(!server.contains("takes_body:false") && !server.contains("ranges:false"), "{server}");
}

/// A branch whose tag property is a `const` of its own tag writes itself: no `serde_json::Value` in between.
#[test]
fn a_const_tag_serializes_without_a_value_tree() {
    let branch = |kind: &str| json!({"type": "object", "required": ["kind"], "properties": {"kind": {"const": kind}}});
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {
            "A": branch("a"), "B": branch("b"),
            "Either": {"oneOf": [{"$ref": "#/components/schemas/A"}, {"$ref": "#/components/schemas/B"}],
                "discriminator": {"propertyName": "kind", "mapping": {"a": "#/components/schemas/A", "b": "#/components/schemas/B"}}},
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(!types.contains("serde_json::to_value(v)"), "{types}");
}

/// A union that is one of its own branches (`Loop` is `Loop` or `null`, `Ping` is `Pong` or a string and `Pong` is
/// `Ping` or a number) generates: a `$ref` to it with a sibling keyword does not spread over its branches for ever, and
/// every walk through its aliases stops.
#[test]
fn a_union_that_is_its_own_branch_generates() {
    let r = |n: &str| json!({"$ref": format!("#/components/schemas/{n}")});
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {
            "Loop": {"anyOf": [r("Loop"), {"type": "null"}]},
            "Ping": {"anyOf": [r("Pong"), {"type": "string"}]},
            "Pong": {"anyOf": [r("Ping"), {"type": "number"}]},
            "Either": {"anyOf": [r("Loop"), {"type": "string", "minLength": 2}]},
            "Holder": {"type": "object", "properties": {
                "e": r("Either"),
                "l": {"$ref": "#/components/schemas/Loop", "minLength": 1},
                "p": {"$ref": "#/components/schemas/Ping", "minLength": 1},
            }},
        }}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    assert!(common::file(&files, "types.rs").contains("pub struct Holder"));
}

/// An `anyOf` or `oneOf` whose branches share a type needs no check of the whole value: decoding checks every keyword
/// of a branch. The first branch that decodes proves an `anyOf`. A `oneOf` decodes every branch and counts.
#[test]
fn an_any_of_is_judged_by_its_variants() {
    let union = |key: &str| {
        json!({key: [
            {"type": "string", "enum": [""]},
            {"type": "string", "maxLength": 5000},
        ]})
    };
    let doc = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Any": union("anyOf"), "One": union("oneOf")}}));
    let types = common::generated(&doc, "types.rs");
    // A union checked whole is the checked type of its variants.
    let checked = |name: &str| types.contains(&format!("pub struct {name}(pub(super) {name}Variants)"));
    assert!(!checked("Any"), "{types}");
    assert!(!checked("One"), "{types}");
    assert!(types.contains("of `oneOf`, not exactly one"), "the `oneOf` counts: {types}");
}

/// `format: time` is Honig's `FullTime` whatever the date library: neither date library has a time with an
/// offset, and `FullTime` stores plain numbers.
#[test]
fn a_time_with_its_offset_is_a_full_time_with_any_date_library() {
    let doc = common::spec(
        "3.1.0",
        &json!({}),
        &json!({"schemas": {"Shift": {"type": "object", "required": ["start"], "properties": {
            "start": {"type": "string", "format": "time"},
        }}}}),
    );
    let types = common::generated(&doc, "types.rs");
    assert!(types.contains("pub start: ::honig::FullTime"), "{types}");
}

/// An open map of one `patternProperties` entry, or a closed map of two, is a field per pattern beside the other names.
#[test]
fn an_open_or_two_pattern_map_is_a_field_per_pattern() {
    let types = |scores: serde_json::Value| {
        let scored = json!({"type": "object", "properties": {"scores": {"$ref": "#/components/schemas/Scores"}}});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Scores": scores, "Scored": scored}}));
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
            .to_owned()
    };
    let int = json!({"type": "integer", "minimum": 0});
    let open = types(json!({"type": "object", "patternProperties": {"^[a-z]+$": int}}));
    assert!(open.contains("pub pattern_1: std::collections::BTreeMap<String, ScoresPattern1>"), "{open}");
    assert!(
        open.contains("pub additional_properties: std::collections::BTreeMap<String, serde_json::Value>"),
        "{open}"
    );
    let two = types(json!({"type": "object", "patternProperties": {"^[a-z]+$": int, "^x": int},
        "additionalProperties": false}));
    assert!(two.contains("pub pattern_2: std::collections::BTreeMap<String, ScoresPattern2>"), "{two}");
    assert!(two.contains("pub additional_properties: Closed"), "{two}");
}

/// A range check states each bound it has (`max: Some(100)`) and leaves the others to `Bounds::NONE`: no four
/// positional options.
#[test]
fn a_range_check_names_its_bounds() {
    let schema = |s: serde_json::Value| json!({"type": "object", "required": ["n"], "properties": {"n": s}});
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Int": schema(json!({"type": "integer", "maximum": 100})),
            "Float": schema(json!({"type": "number", "minimum": 0.5, "maximum": 2, "exclusiveMinimum": 0, "exclusiveMaximum": 3})),
        }}),
    );
    let types = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(types.contains("Bounds{max:Some(100),..Bounds::NONE}"), "{types}");
    assert!(
        types.contains("Bounds{min:Some(0.5),max:Some(2.0),exclusive_min:Some(0.0),exclusive_max:Some(3.0)}"),
        "{types}"
    );
}

/// A checked type prints its pattern once, as `PATTERN`: its check compiles that constant, and Honig writes the
/// message from it.
#[test]
fn a_pattern_is_printed_once_per_check() {
    let doc =
        common::spec("3.2.0", &json!({}), &json!({"schemas": {"Code": {"type": "string", "pattern": "^[A-Z]+$"}}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert_eq!(types.matches("^[A-Z]+$").count(), 1, "{types}");
    assert!(common::squash(&types).contains("Pattern::new(Code::PATTERN)"), "{types}");
}

/// A named type checks its own `not`: a field of it gets no checked type of its own.
#[test]
fn a_field_of_a_type_that_checks_itself_takes_no_second_check() {
    let code = json!({"type": "object", "properties": {"a": {"type": "string"}}, "not": {"required": ["a"]}});
    let holder = json!({"type": "object", "properties": {"code": {"$ref": "#/components/schemas/Code"}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Code": code, "Holder": holder}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub code: Option<Code>"), "{types}");
}

/// An `anyOf` with a branch that asserts nothing is true for every value.
#[test]
fn an_any_of_with_a_branch_of_any_value_is_typed() {
    let money = json!({"type": "object", "properties": {"amount": {"type": "integer"}}});
    let price =
        json!({"type": "object", "properties": {"price": {"anyOf": [{"$ref": "#/components/schemas/Money"}, {}]}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Money": money, "Price": price}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("Money(Box<Money>),\n    Other(serde_json::Value)"), "{types}");
}

/// A `oneOf` whose discriminator picks one branch while two share a type counts the branches that the value decodes
/// as.
#[test]
fn a_one_of_of_shared_types_counts_its_branches() {
    let car = json!({"type": "object", "required": ["wheels"], "properties": {"kind": {"type": "string"}, "wheels": {"type": "integer"}}});
    let van = json!({"type": "object", "required": ["doors"], "properties": {"kind": {"type": "string"}, "doors": {"type": "integer"}}});
    let vehicle = json!({"oneOf": [{"$ref": "#/components/schemas/Car"}, {"$ref": "#/components/schemas/Van"}],
        "discriminator": {"propertyName": "kind"}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Car": car, "Van": van, "Vehicle": vehicle}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("of `oneOf`, not exactly one"), "{types}");
}

/// `patternProperties` beside declared properties is a map per pattern, of the type of its schema: each undeclared
/// name decodes into the map of its pattern, and `additionalProperties: false` refuses the rest. No check inspects the
/// names after decoding. The maps number in the order of the pattern text, so a reorder of the patterns renames none.
#[test]
fn pattern_properties_beside_properties_are_typed_maps() {
    let tags = |first: (&str, serde_json::Value), second: (&str, serde_json::Value)| {
        let mut patterns = serde_json::Map::new();
        patterns.extend([first, second].map(|(p, s)| (p.to_owned(), s)));
        let tags = json!({"type": "object", "properties": {"id": {"type": "string"}},
            "patternProperties": patterns, "additionalProperties": false});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Tags": tags}}));
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
            .to_owned()
    };
    let (x, n) = (("^x_", json!({"type": "string"})), ("^n_", json!({"type": "integer", "minimum": 0})));
    let types = tags(x.clone(), n.clone());
    assert!(types.contains("pub pattern_1: std::collections::BTreeMap<String, TagsPattern1>"), "{types}");
    assert!(types.contains("pub pattern_2: std::collections::BTreeMap<String, String>"), "{types}");
    assert!(types.contains("Closed") && !types.contains("pattern_matches("), "{types}");
    assert_eq!(types, tags(n, x));
}

/// An `enum` or `const` of values that no scalar type represents (numbers with strings, objects) is a type of unit
/// structs that each decode one value: nothing is compared as JSON after decoding.
#[test]
fn values_that_no_scalar_type_holds_are_unit_types() {
    let mixed = json!({"type": "object", "properties": {"size": {"enum": [1, "large", {"w": 2}]}, "unit": {"const": {"si": true}}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Sized": mixed}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("::honig::const_impls!(") && !types.contains("content_equal"), "{types}");
}

/// A `$dynamicRef` to an anchor that one resource declares always lands on it, as its type does: no schema is checked
/// whole.
#[test]
fn a_dynamic_ref_to_one_anchor_is_typed() {
    let tree = json!({"$dynamicAnchor": "node", "type": "object",
        "properties": {"name": {"type": "string"}, "children": {"type": "array", "items": {"$dynamicRef": "#node"}}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Tree": tree}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub children: Option<Vec<Self>>"), "{types}");
}

/// A `$dynamicRef` in a resource with an `$id`, to the one `$dynamicAnchor` of that name, is typed as its target.
#[test]
fn a_dynamic_ref_in_a_resource_with_an_id_is_typed() {
    let list = json!({"$id": "https://example.test/list", "type": "array", "items": {"$dynamicRef": "#items"},
        "$defs": {"item": {"$dynamicAnchor": "items", "type": "string"}}});
    let holder = json!({"type": "object", "required": ["v"], "properties": {"v": list}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Holder": holder}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub v: Vec<String>"), "{types}");
}

/// A schema that refers to a generic and declares its `$dynamicAnchor` at its own root binds the generic's dynamic
/// references to itself: the children of a strict tree are strict trees.
#[test]
fn a_root_dynamic_anchor_binds_the_generic_to_its_site() {
    let tree = json!({"$dynamicAnchor": "node", "type": "object",
        "properties": {"data": {"type": "string"}, "children": {"type": "array", "items": {"$dynamicRef": "#node"}}}});
    let strict = json!({"$dynamicAnchor": "node",
        "$ref": "#/components/schemas/Tree", "maxProperties": 2});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Tree": tree, "StrictTree": strict}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub children: Option<Vec<Self>>"), "{types}");
}

/// A `oneOf` or `anyOf` whose branches no union tells apart (a branch without one `type`) counts the branches that the
/// value decodes as: exactly one of `oneOf`, one at least of `anyOf`.
#[test]
fn a_loose_union_counts_its_branches() {
    for (keyword, check) in [("oneOf", "not exactly one"), ("anyOf", "matches none of `anyOf`")] {
        let v = json!({keyword: [{"type": "integer"}, {"minimum": 2}]});
        let holder = json!({"type": "object", "required": ["v"], "properties": {"v": v}});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Holder": holder}}));
        let types = common::generated(&doc, "types.rs");
        assert!(types.contains(check), "{keyword}: {types}");
    }
}

/// A `$ref` with keywords beside it is the `allOf` of the two: the merged type carries the properties beside it.
#[test]
fn keywords_beside_a_ref_merge_into_its_type() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Str": {"type": "string"},
            "Obj": {"type": "object", "properties": {"a": {"type": "integer"}}},
            "Holder": {"type": "object", "required": ["s", "o", "n"], "properties": {
                "s": {"$ref": "#/components/schemas/Str", "maxLength": 3},
                "o": {"$ref": "#/components/schemas/Obj", "properties": {"b": {"type": "string"}}, "required": ["b"]},
                "n": {"$ref": "#/components/schemas/Obj", "not": {"required": ["a"]}},
            }},
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub b: String"), "{types}");
}

/// A resource that declares a `$dynamicAnchor` and reaches a generic through a plain `$ref` binds it: the outermost
/// resource in the dynamic scope wins (JSON Schema 2020-12 section 8.2.3.2). The list's items are its strings.
#[test]
fn a_resource_binds_the_generic_that_it_reaches() {
    let root = json!({"$id": "https://example.test/root", "type": "object", "required": ["list"],
    "properties": {"list": {"$ref": "list"}},
    "$defs": {
        "item": {"$dynamicAnchor": "item", "type": "string"},
        "list": {"$id": "list", "type": "array", "items": {"$dynamicRef": "#item"},
            "$defs": {"item": {"$dynamicAnchor": "item"}}},
    }});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Root": root}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub list: Vec<String>"), "{types}");
}

/// A resource nested in a binding resource is not in its dynamic scope when it is reached directly: its `$dynamicRef`
/// keeps its own anchor. Only the copy that the binding resource reaches by reference is bound.
#[test]
fn a_nested_resource_reached_directly_keeps_its_anchor() {
    let root = json!({"$id": "https://example.test/main", "type": "object", "required": ["item"],
    "properties": {"item": {"$ref": "item"}},
    "$defs": {"bar": {"$id": "bar", "type": "array", "items": {"$ref": "item"},
        "$defs": {
            "item": {"$id": "item", "type": "object", "properties": {"content": {"$dynamicRef": "#content"}},
                "$defs": {"default": {"$dynamicAnchor": "content", "type": "integer"}}},
            "content": {"$dynamicAnchor": "content", "type": "string"},
        }}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Main": root}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub content: Option<i64>"), "{types}");
}

/// Checks that decode the value as a schema's type (`not`, `oneOf`, `if`) use one buffer of it, with strings borrowed:
/// none clones the value.
#[test]
fn subschema_checks_read_one_buffer() {
    let item = json!({"type": "object", "properties": {"a": {"type": "string"}}, "not": {"required": ["b"]},
        "if": {"required": ["a"]}, "then": {"properties": {"a": {"minLength": 2}}}});
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {"Item": item, "Holder": {"type": "object", "properties": {
            "item": {"$ref": "#/components/schemas/Item"}}}}}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert_eq!(types.matches("::honig::checked_json!(").count(), 1, "{types}");
    assert!(!types.replace("into_value", "").contains("to_value(") && !types.contains(".clone())"), "{types}");
}

/// `contains` on a typed list counts the items of the buffer of the list: no item is written out as JSON again.
#[test]
fn typed_contains_reads_the_buffer() {
    let holder = json!({"type": "object", "properties": {"parcels": {"type": "array",
        "items": {"type": "object", "properties": {"fragile": {"type": "boolean"}}},
        "contains": {"properties": {"fragile": {"const": true}}, "required": ["fragile"]}}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Holder": holder}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("item.matches::<") && !types.contains("to_value(item)"), "{types}");
}

/// A closed `prefixItems` tuple is a Rust tuple, which carries the rules of its items in their types: a field of it, or of a list
/// of it, needs no wrapper that checks the items again.
#[test]
fn a_rust_tuple_is_checked_once() {
    let point = json!({"type": "array", "prefixItems": [{"type": "number"}, {"type": "string"}], "items": false,
        "minItems": 2});
    let route = json!({"type": "object", "required": ["start", "stops"], "properties": {
        "start": {"$ref": "#/components/schemas/Point"},
        "stops": {"type": "array", "items": {"$ref": "#/components/schemas/Point"}}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Point": point, "Route": route}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub start: Point") && types.contains("pub stops: Vec<Point>"), "{types}");
}

/// A resource that `$ref`s a generic beside its own `properties` keeps both: the generic's become a member of `allOf`.
/// The generic's original in `$defs`, reached by nothing once bound, is no `$dynamicRef` that varies.
#[test]
fn a_bound_generic_keeps_the_properties_of_its_site() {
    let v = json!({"$id": "https://t.test/root", "$dynamicAnchor": "meta", "type": "object",
        "properties": {"foo": {"const": "pass"}}, "$ref": "extended",
        "$defs": {"extended": {"$id": "extended", "$dynamicAnchor": "meta", "type": "object",
            "properties": {"bar": {"$ref": "bar"}}},
            "bar": {"$id": "bar", "type": "object", "properties": {"baz": {"$dynamicRef": "extended#meta"}}}}});
    let doc =
        common::spec("3.2.0", &json!({}), &json!({"schemas": {"Case": {"type": "object", "properties": {"v": v}}}}));
    let generated = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap_or_else(|d| panic!("{d:?}"));
    let errors: Vec<_> = generated.diagnostics.0.iter().filter(|d| d.level == crate::diag::Level::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let types = common::file(&generated.files, "types.rs");
    assert!(types.contains("pub foo:") && types.contains("pub bar:"), "{types}");
}

/// A `const` of an object is a unit struct that decodes only that object: no check compares a decoded value as JSON.
#[test]
fn an_object_const_is_a_unit_struct() {
    let origin = json!({"const": {"x": 0, "y": 0}});
    let holder = json!({"type": "object", "properties": {"origin": {"$ref": "#/components/schemas/Origin"}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Origin": origin, "Holder": holder}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub struct Origin;") && !types.contains("content_equal"), "{types}");
}

/// A schema nested deeper than one pass types is a named type filled later: the innermost keyword is still checked.
#[test]
fn a_deeply_nested_schema_is_typed() {
    let mut schema = json!({"type": "string", "maxLength": 2});
    for _ in 0..60 {
        schema = json!({"type": "object", "properties": {"a": schema}});
    }
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Deep": schema}}));
    let generated = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(generated.diagnostics.0.is_empty(), "{:?}", generated.diagnostics);
    let types = common::file(&generated.files, "types.rs");
    assert!(types.contains("Some(2)") && !types.contains("serde_json::Value"), "{types}");
}

/// A site binds its anchor in every generic that it reaches, however long the chain: the 20th still resolves to the
/// site's type, not the generic's own default.
#[test]
fn a_long_chain_of_generics_binds_each() {
    let n = 20;
    let mut schemas = serde_json::Map::new();
    for i in 0..n {
        let next =
            if i + 1 < n { json!({"$ref": format!("https://t.test/g{}", i + 1)}) } else { json!({"type": "string"}) };
        let node = json!({"$dynamicAnchor": "node", "type": "integer"});
        schemas.insert(
            format!("G{i}"),
            json!({"$id": format!("https://t.test/g{i}"), "$defs": {"node": node}, "type": "object",
                "properties": {"me": {"$dynamicRef": "#node"}, "next": next}}),
        );
    }
    let node = json!({"$dynamicAnchor": "node", "type": "boolean"});
    schemas.insert("Site".into(), json!({"$ref": "#/components/schemas/G0", "$defs": {"node": node}}));
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": schemas}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let last = types.split("pub struct SiteG19 {").nth(1).unwrap_or_else(|| panic!("{types}"));
    assert!(last.split('}').next().is_some_and(|body| body.contains("pub me: Option<bool>")), "{types}");
}

/// A client response arm checks the media type of what it received whole in one call on its head and body.
#[test]
fn a_response_arm_checks_its_media_in_one_call() {
    let files = wide_binary("shape-media-of", true);
    let client = common::squash(common::file(&files, "operations.rs"));
    assert!(client.contains(r#"check_media_of(&head,&body,&["application/json","application/xml"])?;"#), "{client}");
    assert!(!client.contains("Some(&body)"), "{client}");
}

/// `*/*` is the least specific key: a response checks `image/*` first and uses `*/*` for anything else, whatever the
/// order of the description.
#[test]
fn any_media_type_is_tried_last() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/a": {"get": {"operationId": "a", "responses": {"200": {"description": "ok", "content": {
            "*/*": {"schema": {"type": "string"}},
            "image/*": {"schema": {"type": "string", "format": "binary"}},
        }}}}}}),
        &json!({}),
    );
    let client = common::generated(&doc, "client.rs");
    assert!(client.contains(r#"media_matches(ct, "image/*")"#), "{client}");
    assert!(!client.contains(r#"media_matches(ct, "*/*")"#), "{client}");
    assert!(client.contains("Any("), "{client}");
}

/// A part's own `encoding`, `prefixEncoding` and `itemEncoding` nest three deep at most: a deeper part keeps no media
/// type of its own.
#[test]
fn a_part_encoding_nests_three_deep_at_most() {
    for seg in ["p", "0", "*"] {
        let mut enc = json!({"contentType": "text/csv"});
        for _ in 0..4 {
            enc = match seg {
                "p" => json!({"encoding": {"p": enc}}),
                "0" => json!({"prefixEncoding": [enc]}),
                _ => json!({"itemEncoding": enc}),
            };
            enc["contentType"] = json!("multipart/mixed");
        }
        let body = json!({"content": {"multipart/form-data": {
            "schema": {"type": "object", "properties": {"f": {}}},
            "encoding": {"f": enc},
        }}});
        let doc = common::spec(
            "3.2.0",
            &json!({"/a": {"post": {"operationId": "a", "requestBody": body, "responses": {"204": {"description": "ok"}}}}}),
            &json!({}),
        );
        let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
        let all: String = files.iter().map(|(_, t)| t.as_str()).collect();
        assert!(all.contains(&format!("\"f/{seg}/{seg}/{seg}\"")), "{all}");
        assert!(!all.contains(&format!("\"f/{seg}/{seg}/{seg}/{seg}\"")), "{all}");
    }
}

/// Binary data in JSON is base64: a field of it turns on Honig's `base64`, as does a list of it.
#[test]
fn binary_data_turns_on_base64() {
    for field in [
        json!({"type": "string", "format": "byte"}),
        json!({"type": "array", "items": {"type": "string", "format": "byte"}}),
    ] {
        let doc = common::spec(
            "3.1.0",
            &json!({}),
            &json!({"schemas": {"Blob": {"type": "object", "properties": {"data": field}}}}),
        );
        let g = common::generate(&doc, &[], &crate::emit::Options::default()).expect("generates");
        assert!(g.runtime_features.contains(&crate::settings::BASE64), "{field}: {:?}", g.runtime_features);
    }
}

/// Unwrapped XML lists whose items share an element name write their items side by side, and none reads back its own:
/// one warning at their object names them all. One alone, or one wrapped, needs none.
#[test]
fn xml_lists_of_one_item_name_are_a_warning() {
    let list = |wrapped: bool| json!({"type": "array", "xml": {"wrapped": wrapped}, "items": {"type": "string", "xml": {"name": "item"}}});
    let made = |props: serde_json::Value| {
        let doc = common::spec(
            "3.1.0",
            &json!({"/b": {"get": {"operationId": "b", "responses": {"200": {"description": "ok",
                "content": {"application/xml": {"schema": {"$ref": "#/components/schemas/Bag"}}}}}}}}),
            &json!({"schemas": {"Bag": {"type": "object", "properties": props}}}),
        );
        common::generate(&doc, &[], &crate::emit::Options::default())
    };
    let warned = |props: serde_json::Value| {
        let made = made(props).expect("a valid description generates");
        made.diagnostics
            .0
            .into_iter()
            .filter(|d| d.pointer.as_str().starts_with("/components/schemas/Bag"))
            .collect::<Vec<_>>()
    };
    let three = warned(json!({"a": list(false), "b": list(false), "c": list(false)}));
    assert!(three.len() == 1 && three[0].pointer == Pointer::from_escaped("/components/schemas/Bag"), "{three:?}");
    assert!(three[0].message.contains("(`a`, `b`, `c` as `<item>`)"), "{three:?}");
    assert!(warned(json!({"a": list(false)})).is_empty(), "one list");
    assert!(warned(json!({"a": list(false), "b": list(true)})).is_empty(), "one wrapped");
}

/// `Content-Type`, `Accept` and `Authorization` headers belong to honig: such a header parameter is left out. A
/// query parameter of that name is the description's own.
#[test]
fn only_header_parameters_of_runtime_names_are_left_out() {
    let doc = common::spec(
        "3.1.0",
        &json!({"/a": {"get": {"operationId": "a", "parameters": [
            {"name": "Authorization", "in": "header", "schema": {"type": "string"}},
            {"name": "accept", "in": "query", "schema": {"type": "string"}},
        ], "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let ops =
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "operations.rs")
            .to_owned();
    assert!(ops.contains("pub accept: Option<String>") && !ops.contains("pub authorization"), "{ops}");
}

/// A response's `summary` leads its doc and its `description` follows, once: the same text is not repeated.
#[test]
fn a_response_summary_and_description_of_one_text_show_once() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "responses": {"200": {"summary": "Found it", "description": "Found it"}}}}}),
        &json!({}),
    );
    let ops =
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "operations.rs")
            .to_owned();
    assert_eq!(ops.matches("Found it").count(), 1, "{ops}");
}

/// Extra derives from the settings go on every type (`*`) or on one by its Rust name, once each, and never a derive
/// that Honig writes itself.
#[test]
fn extra_derives_go_where_the_settings_say() {
    let obj = json!({"type": "object", "properties": {"a": {"type": "string"}}});
    let doc = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Item": obj, "Other": obj}}));
    let derives = |list: Vec<(&str, Vec<&str>)>| {
        let mut opts = crate::emit::Options::default();
        opts.rust.derives =
            list.into_iter().map(|(k, v)| (k.to_owned(), v.into_iter().map(str::to_owned).collect())).collect();
        let types = common::file(&common::generate(&doc, &[], &opts).unwrap().files, "types.rs").to_owned();
        let of = |n: &str| {
            types
                .split("::honig::object!")
                .find(|b| b.contains(&format!("pub struct {n} {{")))
                .unwrap_or_default()
                .to_owned()
        };
        (of("Item"), of("Other"))
    };
    let (item, other) = derives(vec![("Item", vec!["x::Marker", "x::Marker", "Clone"])]);
    assert_eq!((item.matches("x::Marker").count(), other.contains("x::Marker")), (1, false), "{item} {other}");
    let (item, other) = derives(vec![("*", vec!["x::Marker"])]);
    assert!(item.contains("x::Marker") && other.contains("x::Marker"), "{item} {other}");
}

/// A deprecated object type is deprecated as a struct: the attribute sits on the struct inside its macro.
#[test]
fn a_deprecated_object_type_is_a_deprecated_struct() {
    let obj = json!({"type": "object", "deprecated": true, "properties": {"a": {"type": "string"}}});
    let doc = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Old": obj}}));
    let types = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(types.contains("#[deprecated]pubstructOld{"), "{types}");
}

/// A multipart part whose schema gives a `contentMediaType` is sent as that type when `encoding` gives none.
#[test]
fn a_part_takes_the_media_type_of_its_schema() {
    let paths = json!({"/upload": {"post": {
        "requestBody": {"content": {"multipart/form-data": {"schema": {"type": "object", "properties": {
            "icon": {"type": "string", "contentMediaType": "image/png"}}}}}},
        "responses": {"204": {"description": "ok"}}
    }}});
    let doc = common::spec("3.2.0", &paths, &json!({}));
    let ops = common::generated(&doc, "operations.rs");
    assert!(ops.contains(r#"("icon", "image/png")"#), "{ops}");
}

/// `minProperties` and `maxProperties` on a struct count the declared properties that are present and the names that
/// it does not declare.
#[test]
fn a_struct_counts_its_properties() {
    let s = json!({"type": "object", "properties": {"a": {"type": "string", "default": "x"}}, "maxProperties": 1});
    let holder = json!({"type": "object", "properties": {"s": {"$ref": "#/components/schemas/S"}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"S": s, "Holder": holder}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    let flat = common::squash(&types);
    assert!(flat.contains("usize::from(value.a.is_some())") && flat.contains("Counted::Properties"), "{types}");
}

/// A list component with keywords that `Vec` does not carry is a checked type of it, and a field of it needs no
/// wrapper.
#[test]
fn a_list_component_with_keywords_is_a_checked_type() {
    let tags = json!({"type": "array", "items": {"type": "string"}, "maxItems": 3});
    let holder = json!({"type": "object", "properties": {"tags": {"$ref": "#/components/schemas/Tags"}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Tags": tags, "Holder": holder}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub struct Tags(pub(super) Vec<String>);"), "{types}");
    assert!(types.contains("pub tags: Option<Tags>"), "{types}");
}

/// The generated test checks every documented example, however many, each decoded from its JSON text straight into its
/// type: no untyped JSON value on the way.
#[test]
fn every_example_is_decoded_from_its_text() {
    let mut properties = serde_json::Map::new();
    for i in 0..250 {
        properties.insert(format!("p{i}"), json!({"type": "integer", "example": i}));
    }
    let doc =
        common::spec("3.2.0", &json!({}), &json!({"schemas": {"Many": {"type": "object", "properties": properties}}}));
    let opts = crate::emit::Options { tests: true, ..crate::emit::Options::default() };
    let files = common::generate(&doc, &[], &opts).unwrap().files;
    let examples = common::file(&files, "tests.rs");
    assert_eq!(examples.matches("/example\"").count(), 250, "{examples}");
    assert!(examples.contains("serde_json::from_str") && !examples.contains("serde_json::Value"), "{examples}");
}

/// The paths of one operation whose request body is the schema `name`: a request reaches it, so it has a request copy.
fn posting(name: &str) -> serde_json::Value {
    let body = json!({"content": {"application/json": {"schema": {"$ref": format!("#/components/schemas/{name}")}}}});
    json!({"/items": {"post": {"requestBody": body, "responses": {"204": {"description": "none"}}}}})
}

/// The request copy of a type with `readOnly` fields lacks them: the examples, which may contain them, are checked
/// against the type that decodes responses only.
#[test]
fn a_request_copy_takes_no_examples() {
    let s =
        json!({"type": "object", "properties": {"id": {"type": "string", "readOnly": true}}, "example": {"id": "x"}});
    let doc = common::spec("3.2.0", &posting("S"), &json!({"schemas": {"S": s}}));
    let opts = crate::emit::Options { tests: true, ..crate::emit::Options::default() };
    let files = common::generate(&doc, &[], &opts).unwrap().files;
    assert!(common::file(&files, "types.rs").contains("pub struct SRequest"));
    let examples = common::file(&files, "tests.rs");
    assert_eq!(examples.matches("/components/schemas/S/example\"").count(), 1, "{examples}");
}

/// Two request copies with the same fields stay apart when the types they copy have different roles: a judge of a
/// tasting is no lot. Each copy of an object whose properties are all read-only is an empty struct.
#[test]
fn request_copies_of_different_roles_keep_their_names() {
    let only = |name: &str| json!({"type": "object", "properties": {name: {"type": "string", "readOnly": true}}});
    let s = json!({"type": "object", "properties": {
        "judges": {"type": "object", "additionalProperties": only("signedAt")},
        "lot": only("bottledAt"),
    }});
    let doc = common::spec("3.2.0", &posting("Tasting"), &json!({"schemas": {"Tasting": s}}));
    let types = common::generated(&doc, "types.rs");
    for name in ["TastingJudgesValueRequest", "TastingLotRequest"] {
        assert!(types.contains(&format!("pub struct {name} {{}}")), "{name}: {types}");
    }
    assert!(!types.contains("pub type"), "{types}");
}

/// A list whose items are a checked type of their own leaves their checks to that type: it neither writes each item
/// out as JSON nor decodes it a second time.
#[test]
fn a_list_of_checked_items_checks_them_once() {
    let shelves = json!({"type": "array", "items": {"items": {"type": "object", "required": ["sku"], "properties": {"sku": {"type": "string"}}}}});
    let tags = json!({"type": "array", "items": {"type": "string", "maxLength": 3}, "maxItems": 5});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Shelves": shelves, "Tags": tags}}));
    let types = common::generated(&doc, "types.rs");
    let shelves = types.split_once("for Shelves {").and_then(|(_, rest)| rest.split_once("checked_impls!")).unwrap().0;
    assert!(shelves.contains("Ok(Self(value))") && !shelves.contains("to_value"), "{shelves}");
    let tags = types.split_once("for Tags {").and_then(|(_, rest)| rest.split_once("checked_impls!")).unwrap().0;
    assert!(!tags.contains("for (index, v)"), "{tags}");
}

/// A union boxes each object, however small, and each array of a fixed length that stores objects. Any other variant is
/// in place. `From` still takes the branch itself.
#[test]
fn a_union_boxes_each_object() {
    let voucher = json!({"type": "object", "properties": {"code": {"type": "string"}}});
    let limited = json!({"type": "object", "properties": {"code": {"type": "string"}}, "minProperties": 1});
    let fixed = |item: serde_json::Value| json!({"type": "array", "minItems": 2, "maxItems": 2, "items": item});
    let pair = |first: serde_json::Value| json!({"type": "array", "minItems": 2, "maxItems": 2, "prefixItems": [first, {"type": "string"}], "items": false});
    let text = json!({"type": "string"});
    let boxed = |branch: &serde_json::Value| {
        let tender = json!({"oneOf": [branch, {"type": "integer"}]});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Tender": tender}}));
        let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
        let types = common::squash(common::file(&files, "types.rs"));
        let (_, tender) = types.split_once("pubenumTender").unwrap();
        let (variants, impls) = tender.split_once('}').unwrap();
        assert_eq!(variants.contains("(Box<"), impls.contains("(Box::new(branch))"), "{types}");
        assert!(!impls.contains("(branch:Box<"), "{types}");
        variants.contains("(Box<")
    };
    let objects = [voucher.clone(), limited, fixed(voucher.clone()), pair(voucher.clone())];
    assert_eq!(objects.each_ref().map(boxed), [true; 4]);
    let others = [text.clone(), json!({"type": "array", "items": voucher}), fixed(text.clone()), pair(text)];
    assert_eq!(others.each_ref().map(boxed), [false; 4]);
}

/// A response stores a body of up to 32 KiB in place and boxes a larger one: a list of 32 lists of `width` texts of 24
/// bytes each, beside a text.
#[test]
fn a_response_boxes_a_body_above_the_limit() {
    let plan = |width: usize, more: usize| {
        let row = json!({"type": "array", "minItems": width, "maxItems": width, "items": {"type": "string"}});
        let mut properties = json!({"rows": {"type": "array", "minItems": 32, "maxItems": 32, "items": row}});
        let mut required = vec!["rows".to_owned()];
        for i in 0..more {
            properties[format!("note{i}")] = json!({"type": "string"});
            required.push(format!("note{i}"));
        }
        let schema = json!({"type": "object", "required": required, "properties": properties});
        let doc = common::spec(
            "3.2.0",
            &json!({"/plan": {"get": {"operationId": "getPlan", "responses": {
                "200": {"description": "Ok.", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Plan"}}}},
                "404": {"description": "None.", "content": {"text/plain": {"schema": {"type": "string"}}}},
            }}}}),
            &json!({"schemas": {"Plan": schema}}),
        );
        common::squash(&common::generated(&doc, "operations.rs"))
    };
    // 32 * 32 * 24 = 24576 bytes, and 341 more texts make 32760.
    assert!(plan(32, 341).contains("Ok(types::Plan),"));
    assert!(plan(32, 342).contains("Ok(Box<types::Plan>),"));
}

/// A property that is only `allOf: [$ref]` or a nullable `$ref`, with annotations, has the referenced type: no alias
/// named after the property, and no copy numbered after the component.
#[test]
fn a_property_of_one_reference_has_the_referenced_type() {
    let doc = json!({
        "openapi": "3.0.3", "info": {"title": "T", "version": "1"}, "paths": {},
        "components": {"schemas": {
            "TagKey": {"type": "string", "maxLength": 10},
            "Account": {"type": "object", "properties": {"id": {"type": "string"}}},
            "Tag": {"type": "object", "properties": {
                "key": {"allOf": [{"$ref": "#/components/schemas/TagKey"}, {"description": "The key."}]},
                "buyer": {"nullable": true, "allOf": [{"$ref": "#/components/schemas/Account"}]},
                "recipient": {"$ref": "#/components/schemas/Account", "nullable": true},
            }},
        }},
    });
    let types: String = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(types.contains("///Thekey.") && types.contains("pubkey:Option<TagKey>"), "{types}");
    assert!(
        types.contains("pubbuyer:::honig::Nullable<Account>")
            && types.contains("pubrecipient:::honig::Nullable<Account>"),
        "{types}"
    );
    assert!(!types.contains("pubtype"), "{types}");
}

/// A type that a check decodes the value as is named after the type that holds the schema and the keyword:
/// `OrderNot`, not `Not3`. Properties beside an `anyOf` of `required` lists are in every variant already, so no copy
/// of them decodes the value a second time.
#[test]
fn a_check_type_is_named_after_its_owner_and_no_copy_repeats_a_variant() {
    let order = json!({"type": "object", "properties": {"status": {"type": "string"}},
        "not": {"properties": {"status": {"const": "void"}}, "required": ["status"]}});
    let site = json!({"type": "object",
        "properties": {"build_type": {"type": "string"}, "source": {"type": "object", "properties": {"branch": {"type": "string"}}}},
        "anyOf": [{"required": ["build_type"]}, {"required": ["source"]}]});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Order": order, "Site": site}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("matches::<OrderNot>()"), "{types}");
    assert!(!types.contains("pub struct Not") && !types.contains("decode_ref::<Not"), "{types}");
}

/// A check type inside an `allOf` member is named after the member: `OrderAllOf0Not`, not `Not`.
#[test]
fn a_check_type_in_an_all_of_member_is_named_after_it() {
    let order = json!({"type": "object", "properties": {"status": {"type": "string"}},
        "allOf": [{"not": {"properties": {"status": {"const": "void"}}, "required": ["status"]}}]});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Order": order}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("matches::<OrderAllOf0Not>()"), "{types}");
    assert!(!types.contains("pub struct Not"), "{types}");
}

/// The default of an optional enum query parameter refers to `types`, which the operation module then imports.
#[test]
fn the_operation_module_imports_the_types_of_an_optional_enum_default() {
    let sort = json!({"name": "sort", "in": "query", "schema": {"type": ["string", "null"], "enum": ["asc", "desc", null], "default": "asc"}});
    let doc = common::spec(
        "3.2.0",
        &json!({"/catalog": {"get": {"parameters": [sort], "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let ops = common::file(&files, "operations.rs");
    assert!(ops.contains("types::GetCatalogSort::Asc"), "{ops}");
    assert!(ops.contains("use super::super::types;"), "{ops}");
}

/// The type that `contains` checks an item as is named after the property: `ProductTagsContains`, not `Not`.
#[test]
fn a_contains_type_is_named_after_its_property() {
    let product = json!({"type": "object", "properties": {"tags": {"type": "array", "items": {"type": "string"},
        "contains": {"const": "new"}}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Product": product}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub struct ProductTagsContains"), "{types}");
    assert!(!types.contains("pub struct Not"), "{types}");
}

/// One implementation of JSON Schema: the generated types. `generate` judges no example; the generated test decodes
/// each through its type, which refuses one that breaks its schema.
#[test]
fn examples_are_judged_by_the_generated_types_only() {
    let s = json!({"type": "object", "properties": {"n": {"type": "integer", "minimum": 5, "example": 1}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"S": s}}));
    let opts = crate::emit::Options { tests: true, ..crate::emit::Options::default() };
    let generated = common::generate(&doc, &[], &opts).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(generated.diagnostics.0.is_empty(), "{:?}", generated.diagnostics);
    let examples = common::file(&generated.files, "tests.rs");
    assert!(examples.contains("/properties/n/example"), "{examples}");
}

/// Keywords beside an implied shape check the buffer that the value decoded from: the value is not written out again.
#[test]
fn implied_keywords_read_the_decoded_buffer() {
    let s = json!({"properties": {"name": {"type": "string"}}, "required": ["name"], "minLength": 2});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"S": s}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains(", buffered);") && types.contains("Content::Str(text)"), "{types}");
    assert!(!types.contains("to_value(&value).unwrap_or_default()"), "{types}");
}

/// A checked type whose checks see the value as JSON reads it once: the value decodes from the buffer that the checks
/// use, or from its text when a `Decimal` in it keeps its digits.
#[test]
fn a_checked_type_reads_json_once() {
    let item = json!({"type": "object", "properties": {"a": {"type": "string"}}, "not": {"required": ["b"]}});
    let price = json!({"type": "object", "properties": {"net": {"type": "number", "format": "decimal"}},
        "not": {"required": ["b"]}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Item": item, "Price": price}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("checked_deserialize!(Item, ItemProperties, buffered);"), "{types}");
    assert!(types.contains("checked_deserialize!(Price, PriceProperties, once);"), "{types}");
}

/// A property named `json` is no buffer of JSON: checks that only count the fields of a struct decode it once, with
/// no JSON kept beside it.
#[test]
fn a_property_named_json_keeps_the_checks_on_the_struct() {
    let order = json!({"type": "object", "properties": {"json": {"type": "string"}, "xml": {"type": "string"}},
        "dependentRequired": {"json": ["xml"]}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Order": order}}));
    let types = common::generated(&doc, "types.rs");
    assert!(types.contains("value.json"), "{types}");
    assert!(!types.contains("checked_json!"), "{types}");
}

/// The impls that every enum and checked newtype shares come from honig: a module calls them and contains no
/// copy.
#[test]
fn shared_impls_are_runtime_macros_and_not_copies() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Kind": {"type": "string", "enum": ["a", "b"]},
            "Level": {"type": "integer", "enum": [1, 2]},
            "Code": {"type": "string", "pattern": "^[A-Z]+$"},
            "Count": {"type": "integer", "minimum": 1}
        }}),
    );
    let types = common::generated(&doc, "types.rs");
    assert!(!types.contains("macro_rules!"), "{types}");
    for call in [
        r#"::honig::str_enum_impls!(Kind { A => "a", B => "b" })"#,
        "::honig::int_enum_impls!(Level)",
        "::honig::checked_str_impls!(Code)",
    ] {
        assert!(types.contains(call), "{call} in {types}");
    }
    assert!(types.contains("::honig::checked_num_impls!(Count, i64)"), "{types}");
}

/// An inferred tag is a property that every branch requires: a branch that leaves it out also accepts a value without
/// it, which no tag picks.
#[test]
fn an_inferred_tag_is_a_required_property() {
    let tagged = |required_kind: bool| {
        let kind: Vec<&str> = if required_kind { vec!["kind"] } else { vec![] };
        let b_required: Vec<&str> = kind.iter().copied().chain(["n"]).collect();
        let pick = json!({"anyOf": [
            {"type": "object", "required": kind, "properties": {"kind": {"const": "a"}}},
            {"type": "object", "required": b_required, "properties": {"kind": {"const": "b"}, "n": {"type": "integer"}}}
        ]});
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Pick": pick}}));
        let types =
            common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
                .to_owned();
        types.contains(r#"match v.tag("kind")"#)
    };
    assert!(tagged(true), "a required `kind` tags the union");
    assert!(!tagged(false), "a `kind` that may be absent does not");
}

/// A JSON text value gets its impls from a runtime macro: no file writes a macro of its own.
#[test]
fn json_text_impls_are_a_runtime_macro() {
    let text = json!({"type": "string", "contentMediaType": "application/json", "contentSchema": {"type": "integer"}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Text": text}}));
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(!types.contains("macro_rules!"), "{types}");
    assert!(types.contains("::honig::json_text_impls!(Text)"), "{types}");
}

/// Two constants share their impls through a runtime macro: no file writes a macro of its own for them. A response
/// is a plain enum.
#[test]
fn constants_share_runtime_macros_and_responses_are_enums() {
    let q = json!([{"name": "q", "in": "query", "schema": {"type": "string"}}]);
    let op =
        |id: &str| json!({"get": {"operationId": id, "parameters": q, "responses": {"204": {"description": "done"}}}});
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": op("a"), "/b": op("b")}),
        &json!({"schemas": {
            "A": {"const": "a"}, "B": {"const": "b"},
            "C": {"const": {"c": 1}}, "D": {"const": [1]}
        }}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let (types, ops) = (common::file(&files, "types.rs"), common::file(&files, "operations.rs"));
    assert!(!types.contains("macro_rules!") && !ops.contains("macro_rules!"), "{types}{ops}");
    for call in ["::honig::const_impls!(A, VALUE)", "::honig::const_impls!(C)"] {
        assert!(types.contains(call), "{call} in {types}");
    }
    assert!(ops.contains("pub enum Response {") && ops.contains("::honig::default_from_new!(Params)"), "{ops}");
}

/// An object type is one `::honig::object!` that prints as a struct: each field carries the serde attribute of its
/// kind, so the macro walks no field and a struct of any size stays inside the recursion limit.
#[test]
fn an_object_is_one_runtime_macro_with_a_field_per_line() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {"Item": {
            "type": "object",
            "required": ["name"],
            "properties": {"name": {"type": "string"}, "count": {"type": "integer"}, "owner": {"type": ["string", "null"]}}
        }}}),
    );
    let types = common::generated(&doc, "types.rs");
    assert!(types.contains("::honig::object! {"), "{types}");
    assert!(!types.contains("remote = \"Self\""), "{types}");
    let squashed = common::squash(&types);
    let fields = concat!(
        "pubcount:Option<i64>,",
        "#[serde(default,skip_serializing_if=\"::honig::Nullable::is_absent\")]",
        "pubowner:::honig::Nullable<String>",
    );
    assert!(squashed.contains("pubname:String,") && squashed.contains(fields), "{types}");
}

/// Names that collide in Rust (`userId`, `user_id`) are numbered by their sorted wire names, not by where they stand.
/// So after a reorder of properties, enum values, parameters or headers each wire name keeps its Rust name. The
/// declarations keep the order of the description.
#[test]
fn a_reorder_of_colliding_names_changes_nothing() {
    let generate = |flip: bool| {
        let pair = |a: serde_json::Value, b: serde_json::Value| if flip { json!([b, a]) } else { json!([a, b]) };
        let props = |a: &str, b: &str| {
            let mut m = serde_json::Map::new();
            for k in if flip { [b, a] } else { [a, b] } {
                m.insert(k.to_owned(), json!({"type": "string"}));
            }
            serde_json::Value::Object(m)
        };
        let param = |name: &str| json!({"name": name, "in": "query", "schema": {"type": "string"}});
        let header = |a: &str, b: &str| {
            let mut m = serde_json::Map::new();
            for k in if flip { [b, a] } else { [a, b] } {
                m.insert(k.to_owned(), json!({"schema": {"type": "string"}}));
            }
            serde_json::Value::Object(m)
        };
        let doc = common::spec(
            "3.1.0",
            &json!({"/u": {"get": {
                "operationId": "getUser",
                "parameters": pair(param("userId"), param("user_id")),
                "responses": {"200": {"description": "ok", "headers": header("X-Rate", "x_rate"),
                    "content": {"application/json": {"schema": {"$ref": "#/components/schemas/User"}}}}},
            }}}),
            &json!({"schemas": {
                "User": {"type": "object", "properties": props("userId", "user_id")},
                "Kind": {"type": "string", "enum": pair(json!("a-b"), json!("a_b"))},
            }}),
        );
        common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files
    };
    // Every wire name with the Rust name that stores it: a `rename` and its field, a match arm, a query encoded from a
    // field, and a header or query decoded into or encoded from the field named just before it. Builder entries
    // (`field(setter) : Type = "wire"`) print wrapped and refer to the same fields as the struct.
    let pairs = |text: &str| {
        let mut out = Vec::new();
        let (mut field, mut renamed, mut wrapped) = ("", None::<&str>, false);
        for l in text.lines().map(str::trim) {
            if let Some(r) = renamed.take() {
                out.push(format!("{r} {l}"));
            }
            if let Some((name, _)) = l.split_once(": ::honig::") {
                field = name;
            }
            if let Some(name) = l.strip_prefix("if let Some(h) = encode_header(&") {
                field = name;
            }
            // A long call prints its arguments one per line: the field is the first.
            if wrapped {
                field = l.trim_start_matches('&').trim_end_matches(',');
            }
            wrapped = l.ends_with("encode_header(");
            if l.contains("rename =") {
                renamed = Some(l);
            } else if (l.contains("=>") || l.contains("encode_query(")) && l.contains('"') && !l.contains(" : ") {
                out.push(l.to_owned());
            } else if ["query_text(", "joined_header(", "set_header("].iter().any(|c| l.contains(c)) {
                out.push(format!("{field} {l}"));
            }
        }
        out.sort();
        out
    };
    let (a, b) = (generate(false), generate(true));
    let types = common::file(&a, "types.rs");
    assert!(types.contains("user_id2") && types.contains("AB2"), "collisions to number: {types}");
    let found: Vec<String> = a.iter().flat_map(|(_, t)| pairs(t)).collect();
    for wire in ["\"userId\"", "\"user_id\"", "\"X-Rate\"", "\"x_rate\""] {
        assert!(found.iter().filter(|l| l.contains(wire)).count() >= 2, "{wire}: {found:#?}");
    }
    for (file, text) in &a {
        let (x, y) = (pairs(text), b.iter().find(|(f, _)| f == file).map(|(_, t)| pairs(t)).unwrap_or_default());
        assert_eq!(x, y, "{file}");
    }
}

/// Two required values of the same type could swap in a positional `new`: such a type or `Params` has only its builder,
/// which accepts them by name. One whose required values all differ in type keeps `new`.
#[test]
fn new_exists_only_where_no_two_required_values_can_swap() {
    let doc = common::spec(
        "3.2.0",
        &json!({
            "/orgs/{org}/repos/{repo}": {"get": {"operationId": "getRepo",
                "parameters": [
                    {"name": "org", "in": "path", "required": true, "schema": {"type": "string"}},
                    {"name": "repo", "in": "path", "required": true, "schema": {"type": "string"}}
                ],
                "responses": {"204": {"description": "ok"}}}},
            "/orders/{id}": {"get": {"operationId": "getOrder",
                "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}}],
                "responses": {"204": {"description": "ok"}}}}
        }),
        &json!({"schemas": {
            "Person": {"type": "object", "required": ["first_name", "last_name"],
                "properties": {"first_name": {"type": "string"}, "last_name": {"type": "string"}}},
            "Point": {"type": "object", "required": ["x", "label"],
                "properties": {"x": {"type": "number"}, "label": {"type": "string"}}}
        }}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let types = common::file(&files, "types.rs");
    let ops = common::file(&files, "operations.rs");
    let (outside, ops) = (without_builders(types), without_builders(ops));
    assert!(!outside.contains("impl Person {"), "no positional new for two strings: {types}");
    assert!(outside.contains("impl Point {"), "a number and a string cannot swap: {types}");
    assert!(types.contains("pub struct Person<"), "Person has its builder: {types}");
    assert!(!op_module(&ops, "get_repo").contains("fn new("), "two string path parameters: {ops}");
    assert!(op_module(&ops, "get_order").contains("fn new("), "one path parameter: {ops}");
}

/// Untitled inline branches and colliding variant names follow the sorted schema text of their branch, so a reorder of
/// `anyOf` branches keeps every name on the same branch.
#[test]
fn a_reorder_of_union_branches_keeps_their_names() {
    let items = |flip: bool| {
        let mut branches = vec![
            json!({"type": "object", "required": ["a"], "properties": {"a": {"type": "string"}}}),
            json!({"type": "object", "required": ["b"], "properties": {"b": {"type": "string"}}}),
            json!({"type": "string", "pattern": "^x"}),
            json!({"type": "string", "pattern": "^y"}),
        ];
        if flip {
            branches.reverse();
        }
        let doc = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Any": {"anyOf": branches}}}));
        let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
        // Each top-level item with its lines sorted: a name stays with what it contains, whatever the order. The guards
        // `fit_<i>` of `Deserialize` are numbered by position and named nowhere else.
        let mut items: Vec<Vec<String>> = Vec::new();
        for l in common::file(&files, "types.rs").lines().filter(|l| !l.contains("fit_")) {
            match items.last_mut() {
                Some(item) if l.starts_with(' ') || l.starts_with('}') || l.starts_with(')') => {
                    item.push(l.trim().to_owned());
                }
                _ => items.push(vec![l.to_owned()]),
            }
        }
        for item in &mut items {
            item.sort();
        }
        items.sort();
        items
    };
    let first = items(false);
    assert!(first.iter().flatten().any(|l| l.contains("String2")), "{first:#?}");
    assert_eq!(first, items(true));
}

/// A generated module calls Honig by its path: it has no `runtime.rs` and no `runtime::`. Its root re-exports the items
/// of Honig that the generated signatures refer to, and none that they do not.
#[test]
fn a_module_calls_honig_by_its_path() {
    let ok = json!({"description": "ok", "content": {"application/json": {"schema": {"type": "string"}}}});
    let paths = json!({"/a": {"get": {"operationId": "a", "responses": {"200": ok}}}});
    let files = common::generate(&common::spec("3.2.0", &paths, &json!({})), &[], &crate::emit::Options::default())
        .unwrap()
        .files;
    assert!(files.iter().all(|(name, text)| name != "runtime.rs" && !text.contains("runtime::")), "{files:#?}");
    let root = common::squash(common::file(&files, "mod.rs"));
    let listed = root.split_once("pubuse::honig::{").and_then(|(_, rest)| rest.split_once('}')).map(|(l, _)| l);
    let listed: Vec<&str> = listed.unwrap_or_default().split(',').filter(|n| !n.is_empty()).collect();
    assert!(listed.contains(&"ApiError") && !listed.contains(&"block_on"), "{root}");
    for name in listed {
        let used = files.iter().any(|(f, text)| f != "mod.rs" && text.contains(&format!("::honig::{name}")));
        assert!(used, "`{name}` is re-exported but no generated file refers to it");
    }
}

/// A module generated by an earlier version has a `runtime.rs`. Generating again removes it: no file refers to it.
#[test]
fn generating_removes_the_runtime_file_of_an_earlier_run() {
    let dir = std::env::temp_dir().join(format!("honig-old-runtime-{}", std::process::id())).join("api");
    let old = dir.join("runtime.rs");
    crate::disk::write(&old, "// @generated by honig\npub use honig::*;\n").unwrap();
    let files = common::generate(&common::spec("3.2.0", &json!({}), &json!({})), &[], &crate::emit::Options::default())
        .unwrap()
        .files;
    crate::disk::write_module(&dir, &dir.join("mod.rs"), &files).unwrap();
    assert!(!crate::disk::is_file(&old) && crate::disk::is_file(&dir.join("mod.rs")));
}

/// The body of a list macro reads as Rust: one entry per line. `prettyplease` prints a macro body as raw tokens.
#[test]
fn macro_bodies_print_one_entry_per_line() {
    let status = json!({"type": "string", "enum": ["delivered", "packed", "paid", "shipped"]});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"OrderStatus": status}}));
    let types = common::generated(&doc, "types.rs");
    let list = "::honig::str_enum_impls!(\n    OrderStatus {\n        Delivered => \"delivered\",\n        Packed => \"packed\",\n";
    assert!(types.contains(list), "{types}");
}

/// A keyword beside a `$ref` to a checked type (`minLength` beside a `maxLength` type) is not the type's own: the field
/// gets a checked type of its own.
#[test]
fn a_keyword_beside_a_checked_type_gets_a_type_of_its_own() {
    let code = json!({"type": "string", "maxLength": 9});
    let holder =
        json!({"type": "object", "properties": {"code": {"$ref": "#/components/schemas/Code", "minLength": 2}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Code": code, "Holder": holder}}));
    let types = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(types.contains("pubcode:Option<HolderCodeChecked>"), "{types}");
}

/// The default of a number field is a literal of the field's Rust type, for every width: `5i8`, `5u16`, `1.5f32`.
#[test]
fn a_number_default_is_a_literal_of_its_width() {
    let field = |t: &str, f: &str, d: serde_json::Value| json!({"type": t, "format": f, "default": d});
    let fields = json!({"a": field("integer", "int8", json!(5)), "b": field("integer", "int16", json!(5)),
        "c": field("integer", "uint8", json!(5)), "d": field("integer", "uint16", json!(5)),
        "e": field("integer", "uint32", json!(5)), "f": field("number", "double", json!(1.5)),
        "g": field("number", "float", json!(1.5))});
    let doc =
        common::spec("3.2.0", &json!({}), &json!({"schemas": {"Widths": {"type": "object", "properties": fields}}}));
    let types: String = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    for (t, literal) in [
        ("i8", "5i8"),
        ("i16", "5i16"),
        ("u8", "5u8"),
        ("u16", "5u16"),
        ("u32", "5u32"),
        ("f64", "1.5f64"),
        ("f32", "1.5f32"),
    ] {
        assert!(types.contains(&format!("->{t}{{{literal}}}")), "{literal}: {types}");
    }
}

/// A field of an alias of a checked type (`A: $ref S`, `S` with `not`) is that type: `S` checks its keywords, so the
/// field gets no second check of them.
#[test]
fn an_alias_of_a_checked_type_is_checked_once() {
    let schemas = json!({"schemas": {"S": {"type": "string", "not": {"const": "x"}}, "A": {"$ref": "#/components/schemas/S"},
        "Holder": {"type": "object", "properties": {"a": {"$ref": "#/components/schemas/A"}}}}});
    let doc = common::spec("3.2.0", &json!({}), &schemas);
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub a: Option<A>") && !types.contains("pub struct HolderA("), "{types}");
}

/// `xml` is a feature only for an XML body or a part whose `encoding.contentType` lists XML. A multipart body needs
/// `base64`.
#[test]
fn codec_features_follow_the_description() {
    let features = |body: serde_json::Value| {
        let paths = json!({"/a": {"post": {"operationId": "a",
            "requestBody": {"content": body}, "responses": {"204": {"description": "ok"}}}}});
        let doc = common::spec("3.2.0", &paths, &json!({}));
        common::generate(&doc, &[], &crate::emit::Options::default()).expect("generates").runtime_features
    };
    let object = json!({"type": "object", "properties": {"meta": {"type": "object"}}});
    let part =
        |types: &str| json!({"multipart/form-data": {"schema": object, "encoding": {"meta": {"contentType": types}}}});
    let (xml, base64) = (&crate::settings::XML, &crate::settings::BASE64);
    let plain = features(json!({"application/json": {"schema": object}}));
    assert!(!plain.contains(xml) && !plain.contains(base64), "{plain:?}");
    let listed = features(part("application/json, application/xml"));
    assert!(listed.contains(xml), "{listed:?}");
    let json_part = features(part("application/json"));
    assert!(!json_part.contains(xml) && json_part.contains(base64), "{json_part:?}");
}

/// A tag that each branch pins through `allOf` members makes a tagged union when the pin is `MAX_SCHEMA_DEPTH` deep or
/// less. One level deeper the pin is not seen: the union counts the branches that a value matches, as `oneOf` says.
#[test]
fn a_tag_pinned_deep_in_all_of_is_seen_up_to_the_depth_limit() {
    let item = |depth: usize| {
        let pin = |tag: &str| {
            let own = json!({"type": "object", "required": ["kind"], "properties": {"kind": {"const": tag}}});
            (0..depth).fold(own, |x, _| json!({"allOf": [x]}))
        };
        let union = json!({"oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
            "discriminator": {"propertyName": "kind"}});
        let doc = common::spec(
            "3.2.0",
            &json!({}),
            &json!({"schemas": {"Candle": pin("Candle"), "Jar": pin("Jar"),
            "Item": union}}),
        );
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
            .to_owned()
    };
    let tagged = item(8);
    assert!(tagged.contains("pub enum Item {") && tagged.contains(r#"v.tag("kind")"#), "{tagged}");
    let counted = item(9);
    assert!(counted.contains("pub struct Item(pub(super) ItemVariants);"), "{counted}");
}

/// A union's variants take their names from their branches: a `$dynamicRef` from its target, a lone array branch is
/// `Array` and several are named by their items, a short `enum` by its values, and branches that share a prefix by the
/// rest. A hint that another variant has already leaves the branch numbered. A branch that any value passes is the `Other` that the union has already.
#[test]
fn union_variants_take_the_names_of_their_branches() {
    let product = |p: &str| json!({"type": "object", "required": [p], "properties": {p: {"type": "string"}}});
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {
            "Product": {"$dynamicAnchor": "product", "type": "object", "properties": {"sku": {"type": "string"}}},
            "ProductCandle": product("batch"),
            "ProductJar": product("serial"),
            "Line": {"oneOf": [{"$dynamicRef": "#/components/schemas/Product"}, {"type": "integer"}]},
            "Skus": {"oneOf": [{"type": "array", "items": {"type": "string"}}, {"type": "integer"}]},
            "Shelf": {"oneOf": [{"type": "array", "items": {"type": "string"}, "minItems": 1},
                {"type": "array", "items": {"$ref": "#/components/schemas/ProductCandle"}, "minItems": 1}]},
            "Size": {"oneOf": [{"type": "string", "enum": ["s", "m", "l"]}, {"type": "integer"}]},
            "Grade": {"oneOf": [{"type": "string", "enum": ["a", "b", "c", "d"]}, {"type": "integer"}]},
            "Item": {"oneOf": [{"$ref": "#/components/schemas/ProductCandle"}, {"$ref": "#/components/schemas/ProductJar"}]},
            "Pair": {"oneOf": [{"$ref": "#/components/schemas/ProductCandle"},
                {"type": "object", "required": ["product_candle"], "properties": {"product_candle": {"type": "integer"}}}]},
            "Note": {"oneOf": [{"type": "string"}, {"$comment": "any value"}]},
        }}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub enum LineVariants {\n    Product(Box<Product>)"), "{types}");
    assert!(types.contains("pub enum Skus {\n    Array(Vec<String>)"), "{types}");
    assert!(
        types.contains("    StringArray(ShelfStringArray),\n    ProductCandleArray(ShelfProductCandleArray)"),
        "{types}"
    );
    assert!(types.contains("pub enum Size {\n    SOrMOrL(SizeSOrMOrL)"), "{types}");
    assert!(types.contains("pub enum Grade {\n    String1(GradeString1)"), "more than three values: {types}");
    assert!(types.contains("pub enum Item {\n    Candle(Box<ProductCandle>),\n    Jar(Box<ProductJar>)"), "{types}");
    assert!(
        types.contains("pub enum Pair {\n    ProductCandle(Box<ProductCandle>),\n    Object1(Box<PairObject1>)"),
        "{types}"
    );
    assert!(
        types.contains("pub enum NoteVariants {\n    String(String),\n    Other(serde_json::Value),\n}"),
        "{types}"
    );
}

/// `required` beside a union applies to each branch: a property that a branch declares is required there.
#[test]
fn a_requirement_beside_a_union_reaches_each_branch() {
    let branch =
        |p: &str| json!({"type": "object", "properties": {"batch": {"type": "string"}, p: {"type": "string"}}});
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {"Item": {"type": "object", "required": ["batch"], "oneOf": [branch("title"), branch("serial")]}}}),
    );
    let types = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(types.contains("pub fn new(batch: impl Into<String>) -> Self {"), "{types}");
}

/// A description of types alone gives a client and a server that import no operations: there are none to refer to.
#[test]
fn a_description_without_operations_imports_none() {
    let doc = common::spec(
        "3.2.0",
        &json!({}),
        &json!({"schemas": {"Product": {"type": "object", "properties": {"sku": {"type": "string"}}}}}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    for file in ["client.rs", "server.rs"] {
        let text = common::file(&files, file);
        assert!(!text.contains("use super::operations as ops;"), "{file}: {text}");
    }
}

/// Two aliases of one type swap without a type error: a struct or an operation that needs both gets no positional
/// `new`, whatever order the description gives them. Its builder names each value.
#[test]
fn aliases_of_one_type_give_no_positional_new() {
    let alias = |n: &str| json!({"$ref": format!("#/components/schemas/{n}")});
    let doc = common::spec(
        "3.2.0",
        &json!({"/products/{sku}": {"post": {
            "operationId": "rename",
            "parameters": [
                {"name": "sku", "in": "path", "required": true, "schema": alias("Sku")},
                {"name": "title", "in": "query", "required": true, "schema": alias("Title")},
            ],
            "responses": {"204": {"description": "ok"}},
        }}}),
        &json!({"schemas": {
            "Sku": {"type": "string"},
            "Title": {"type": "string"},
            "Listing": {"type": "object", "required": ["sku", "title"], "properties": {"sku": alias("Sku"), "title": alias("Title")}},
        }}),
    );
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let types = common::file(&files, "types.rs");
    assert!(types.contains("pub type Sku = String;") && !types.contains("fn new(sku"), "{types}");
    let ops = common::file(&files, "operations.rs");
    assert!(!ops.contains("fn new(sku"), "{ops}");
}

/// Every `OAuth` flow function takes the client, then the client id and its secret: the place of the three does not
/// change from one flow to the next.
#[test]
fn every_oauth_flow_takes_the_client_first() {
    let token = "https://id.example/token";
    let flows = json!({
        "password": {"tokenUrl": token, "refreshUrl": token, "scopes": {}},
        "authorizationCode": {"authorizationUrl": "https://id.example/authorize", "tokenUrl": token, "scopes": {}},
    });
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "security": [{"app": []}], "responses": {"204": {"description": "ok"}}}}}),
        &json!({"securitySchemes": {"app": {"type": "oauth2", "flows": flows}}}),
    );
    let client = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "client.rs",
    ));
    for f in ["exchange_password", "exchange_code", "exchange_refresh_token"] {
        assert!(client.contains(&format!("fn{f}(client:&Client,app:&::honig::OAuthClient,")), "{f}: {client}");
    }
}

/// A response variant has a constructor that takes each of its values, an optional header as an `Option`: leaving a
/// header out is a `None` that the handler writes. Two headers of one type could swap through a reorder of the
/// description: that variant has none, and its literal names each value.
#[test]
fn a_response_is_built_from_each_of_its_values() {
    let header = |t: &str| json!({"schema": {"type": t}});
    let ok = |headers: serde_json::Value| {
        json!({"200": {"description": "ok", "headers": headers,
        "content": {"application/json": {"schema": {"type": "string"}}}}})
    };
    let ops = |headers: serde_json::Value| {
        let doc =
            common::spec("3.2.0", &json!({"/a": {"get": {"operationId": "a", "responses": ok(headers)}}}), &json!({}));
        common::squash(common::file(
            &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
            "operations.rs",
        ))
    };
    let distinct = ops(json!({"X-Total": header("integer"), "X-Cursor": header("string")}));
    assert!(distinct.contains("pubconstfnok(body:String,x_total:Option<i64>,x_cursor:Option<String>)"), "{distinct}");
    let alike = ops(json!({"X-Total": header("integer"), "X-Page": header("integer")}));
    assert!(!alike.contains("fnok("), "{alike}");
}

/// A status range is a variant named by its class as RFC 9110 section 15 names it: `2XX` is `Successful`.
#[test]
fn a_2xx_range_is_successful() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"operationId": "a", "responses": {"2XX": {"description": "ok"}}}}}),
        &json!({}),
    );
    let ops = common::generated(&doc, "operations.rs");
    assert!(ops.contains("Successful { status: SuccessfulStatus }"), "{ops}");
}

/// A shared property of a `Copy` type is returned by value, any other by reference.
#[test]
fn a_union_returns_a_shared_copy_property_by_value() {
    let object = |extra: &str| {
        json!({"type": "object", "required": ["name", "seats", "size", "cents", extra], "properties": {
            "name": {"type": "string"}, "seats": {"type": "integer"}, extra: {"type": "string"},
            "size": {"$ref": "#/components/schemas/Size"}, "cents": {"$ref": "#/components/schemas/Cents"}}})
    };
    let schemas = json!({
        "A": object("brand"), "B": object("bank"),
        "U": {"oneOf": [{"$ref": "#/components/schemas/A"}, {"$ref": "#/components/schemas/B"}]},
        "Size": {"type": "string", "enum": ["small", "large"]}, "Cents": {"type": "integer", "minimum": 0},
    });
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": schemas}));
    let code = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let code = common::file(&code, "types.rs");
    assert!(code.contains("pub fn seats(&self) -> i64"), "{code}");
    assert!(code.contains("pub fn size(&self) -> Size"), "{code}");
    assert!(code.contains("pub fn cents(&self) -> Cents"), "{code}");
}

/// A response type moves out of its request type when every shared field has one type, each property that only the
/// response has is required, and no two of them have one Rust type.
#[test]
fn a_response_type_moves_out_of_its_request_type() {
    let types = |properties: serde_json::Value, required: &[&str]| {
        let item = json!({"type": "object", "required": required, "properties": properties});
        let doc = common::spec("3.2.0", &posting("Item"), &json!({"schemas": {"Item": item}}));
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
            .to_owned()
    };
    let id = json!({"type": "integer", "readOnly": true});
    let code = types(
        json!({"id": id, "name": {"type": "string"}, "cost": {"type": "integer", "writeOnly": true}}),
        &["id", "name"],
    );
    assert!(code.contains("pub fn from_request(request: ItemRequest, id: i64) -> Self"), "{code}");
    let code = types(json!({"id": id, "name": {"type": "string"}}), &["name"]);
    assert!(!code.contains("from_request"), "an optional argument: {code}");
    let code = types(json!({"id": id, "rank": id, "name": {"type": "string"}}), &["id", "rank"]);
    assert!(!code.contains("from_request"), "two arguments of one type: {code}");
}

/// A long string enum prints its values one per line, as an `enum` reads: `prettyplease` would wrap them as text.
#[test]
fn a_long_string_enum_prints_one_value_per_line() {
    let kinds = json!({"type": "string", "enum": ["accessory", "course", "honey", "subscription", "tasting"]});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"ProductType": kinds}}));
    let code = common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
        .to_owned();
    assert!(
        code.contains("    ProductType {\n        Accessory => \"accessory\",\n        Course => \"course\",\n"),
        "{code}"
    );
}

/// A length of `0` or more is every length: `from_static` compares no `u64` with `>= 0`, which warns in the crate of the
/// user.
#[test]
fn a_zero_minimum_length_is_no_test() {
    let types = |schema: serde_json::Value| {
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Note": schema}}));
        common::file(&common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files, "types.rs")
            .to_owned()
    };
    let bounded = types(json!({"type": "string", "minLength": 0, "maxLength": 140}));
    assert!(bounded.contains("n <= 140") && !bounded.contains("n >= 0"), "{bounded}");
    let any = types(json!({"type": "string", "minLength": 0}));
    assert!(!any.contains("n >= 0") && !any.contains("char_count"), "{any}");
}

/// A component named like a standard type adds nothing when it is a plain alias: references to it are that type. One
/// with its own type keeps the name with the keyword escape, and a union variant keeps the plain name.
#[test]
fn a_component_named_like_a_standard_type() {
    let doc = json!({
        "openapi": "3.2.0", "info": {"title": "T", "version": "1"}, "paths": {},
        "components": {"schemas": {
            "String": {"type": "string"},
            "Vec": {"type": "array", "items": {"$ref": "#/components/schemas/String"}},
            "Result": {"type": "string", "minLength": 1},
            "Price": {"oneOf": [{"type": "string"}, {"type": "number"}]},
            "Product": {"type": "object", "required": ["name"], "properties": {
                "name": {"$ref": "#/components/schemas/String"},
                "tags": {"$ref": "#/components/schemas/Vec"},
                "code": {"$ref": "#/components/schemas/Result"},
                "price": {"$ref": "#/components/schemas/Price"},
            }},
        }},
    });
    let types: String = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(types.contains("pubname:String") && types.contains("pubtags:Option<Vec<String>>"), "{types}");
    assert!(types.contains("pubstructResult_(") && types.contains("pubcode:Option<Result_>"), "{types}");
    assert!(types.contains("String(String)"), "{types}");
    assert!(!types.contains("pubtype") && !types.contains("String2"), "{types}");
}

/// A struct with a rule about the whole value keeps its name as the checked type. Its plain struct is named after the
/// properties that it holds.
#[test]
fn the_plain_struct_of_a_checked_struct_is_named_after_its_properties() {
    let doc = json!({
        "openapi": "3.2.0", "info": {"title": "T", "version": "1"}, "paths": {},
        "components": {"schemas": {
            "Product": {"type": "object", "dependentRequired": {"discount": ["price"]}, "properties": {
                "price": {"type": "integer"}, "discount": {"type": "integer"},
            }},
        }},
    });
    let types: String = common::squash(common::file(
        &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
        "types.rs",
    ));
    assert!(types.contains("pubstructProductProperties{"), "{types}");
    assert!(!types.contains("ProductFields"), "{types}");
}

/// The server list of the description is in `operations.rs`, beside the server of each operation, and not in `client.rs`.
#[test]
fn the_server_list_is_in_the_operations() {
    let mut doc = common::spec("3.2.0", &json!({}), &json!({}));
    doc["servers"] = json!([{"url": "https://shop.example.com/v1"}]);
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    assert!(common::file(&files, "operations.rs").contains("pub const SERVERS"));
    assert!(!common::file(&files, "client.rs").contains("SERVERS"));
}

/// The enum of the operations is in `operations.rs`, which client and server share, and the root does not re-export it.
#[test]
fn the_operation_enum_is_in_the_operations() {
    let ok = json!({"responses": {"204": {"description": "ok"}}});
    let doc = common::spec("3.2.0", &json!({"/a": {"get": ok}}), &json!({}));
    let options = crate::emit::Options { server: None, ..crate::emit::Options::default() };
    let files = common::generate(&doc, &[], &options).unwrap().files;
    assert!(common::file(&files, "operations.rs").contains("pub enum Operation"));
}

/// A union reads a property without a `match` only when every branch has it with a value and one type, and takes a
/// branch with `into` only when no two branches have one type.
#[test]
fn a_union_reads_only_what_every_branch_has() {
    let types = |schemas: serde_json::Value| {
        let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": schemas}));
        without_builders(common::file(
            &common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files,
            "types.rs",
        ))
    };
    let object = |required: &[&str]| {
        json!({"type": "object", "required": required,
            "properties": {"name": {"type": "string"}, "note": {"type": "string"}, "seats": {"type": "integer"}}})
    };
    let mut both = object(&["name", "seats"]);
    both["properties"]["seats"] = json!({"type": "string"});
    let union = json!({"oneOf": [{"$ref": "#/components/schemas/A"}, {"$ref": "#/components/schemas/B"}]});
    let code = types(json!({"A": object(&["name", "seats"]), "B": both, "U": union}));
    assert!(!code.contains("fn note("), "an optional property has no getter: {code}");
    assert!(!code.contains("fn seats("), "two types of one property have no getter: {code}");
    assert!(code.contains("impl From<A> for U"), "{code}");
    let same = json!({"anyOf": [{"$ref": "#/components/schemas/Sku"}, {"$ref": "#/components/schemas/Title"}]});
    let code = types(json!({"Sku": {"type": "string"}, "Title": {"type": "string"}, "Code": same}));
    assert!(!code.contains("impl From<"), "two branches of one type: {code}");
}

/// A client sends a header value known when the code is generated as it is, without checking it again per request. A
/// value that `HeaderValue::from_static` would refuse still goes through `set_header`, which refuses it.
#[test]
fn an_accept_header_known_when_generating_is_static() {
    let accept = |media: &str| {
        let doc = common::spec(
            "3.1.0",
            &json!({"/a": {"get": {"operationId": "a", "responses": {"200": {
                "description": "ok", "content": {media: {"schema": {"type": "string"}}},
            }}}}}),
            &json!({}),
        );
        let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
        let code: String = files.iter().map(|(_, text)| text.as_str()).collect();
        (code.contains("ACCEPT"), code.contains(r#"set_header(&mut req, "Accept""#))
    };
    assert_eq!(accept("text/plain"), (true, false));
    assert_eq!(accept("text/pl\u{e4}in"), (false, true), "not ASCII");
}

/// An object derives only the serde traits that the generated code calls: a client encodes a request and a server
/// decodes it. A response, a type that no operation reaches and every type with both halves keep both.
#[test]
fn an_object_derives_the_serde_traits_of_its_side() {
    let order = json!({"type": "object", "properties": {"line": {"$ref": "#/components/schemas/Line"}}});
    let line = json!({"type": "object", "properties": {"sku": {"type": "string"}}});
    let receipt = json!({"type": "object", "properties": {"total": {"type": "integer"}}});
    let body = |name: &str| {
        let schema = json!({"$ref": format!("#/components/schemas/{name}")});
        json!({"description": "ok", "content": {"application/json": {"schema": schema}}})
    };
    let post = json!({"operationId": "order", "requestBody": body("Order"), "responses": {"200": body("Receipt")}});
    let paths = json!({"/orders": {"post": post}});
    let schemas = json!({"schemas": {"Order": order, "Line": line, "Receipt": receipt, "Catalog": line}});
    let doc = common::spec("3.2.0", &paths, &schemas);
    let sides = |opts: crate::emit::Options| {
        let files = common::generate(&doc, &[], &opts).expect("generates").files;
        let types = common::file(&files, "types.rs").split_whitespace().collect::<Vec<_>>().join(" ");
        ["Order", "Line", "Receipt", "Catalog"].map(|name| {
            let object = types.split("::honig::object! {").find(|o| o.contains(&format!("pub struct {name} {{")));
            let impls = object.and_then(|o| o.trim_start().strip_prefix("#[impls(")?.split_once(")]"));
            impls.map_or_else(|| panic!("no object {name}"), |(sides, _)| sides.to_owned())
        })
    };
    let both = "Serialize, Deserialize";
    let defaults = crate::emit::Options::default;
    assert_eq!(sides(defaults()), [both; 4]);
    assert_eq!(sides(crate::emit::Options { server: None, ..defaults() }), ["Serialize", "Serialize", both, both]);
    assert_eq!(sides(crate::emit::Options { client: None, ..defaults() }), ["Deserialize", "Deserialize", both, both]);
    let mut listed = crate::emit::Options { server: None, ..defaults() };
    listed.rust.derives = vec![("Order".to_owned(), vec!["serde::Deserialize".to_owned()])];
    assert_eq!(sides(listed), [both; 4], "a derive setting adds the side to the type and what it refers to");
}

/// A JSON text value encodes and decodes what it carries, so that type derives both serde traits on either side.
#[test]
fn a_json_text_value_carries_both_serde_traits() {
    let part = json!({"contentMediaType": "application/json", "contentSchema": {"$ref": "#/components/schemas/Order"}});
    let form = json!({"type": "object", "required": ["order"], "properties": {"order": part}});
    let body = json!({"required": true, "content": {"multipart/form-data": {"schema": form}}});
    let post = json!({"operationId": "order", "requestBody": body, "responses": {"204": {"description": "done"}}});
    let order = json!({"type": "object", "properties": {"sku": {"type": "string"}}});
    let doc = common::spec("3.2.0", &json!({"/orders": {"post": post}}), &json!({"schemas": {"Order": order}}));
    let server = crate::emit::Options { client: None, ..crate::emit::Options::default() };
    let client = crate::emit::Options { server: None, ..crate::emit::Options::default() };
    for opts in [server, client] {
        let files = common::generate(&doc, &[], &opts).expect("generates").files;
        let types = common::squash(common::file(&files, "types.rs"));
        let order = types.split("::honig::object!{").find(|o| o.contains("pubstructOrder{")).expect("an object Order");
        assert!(order.starts_with("#[impls(Serialize,Deserialize)]"), "{order}");
    }
}

/// The default of a checked type is built with call syntax, through the type that its aliases refer to: `Name(20)`.
#[test]
fn a_checked_default_is_built_by_its_declared_type() {
    let object = json!({"type": "object", "properties": {
        "limit": {"type": "integer", "format": "int32", "minimum": 1, "default": 20}}});
    let doc = common::spec("3.2.0", &json!({}), &json!({"schemas": {"Badge": object, "Product": object}}));
    let types = common::squash(&common::generated(&doc, "types.rs"));
    assert!(types.contains("pubtypeProductLimit=BadgeLimit;"), "{types}");
    assert_eq!(types.matches("BadgeLimit(20i32)").count(), 2, "{types}");
}

/// A description without prose generates no docs: each doc line comes from the description.
#[test]
fn docs_come_only_from_the_description() {
    let flows = json!({
        "password": {"tokenUrl": "/token", "refreshUrl": "/refresh", "scopes": {"read": ""}},
        "clientCredentials": {"tokenUrl": "/token", "scopes": {}},
        "authorizationCode": {"authorizationUrl": "/authorize", "tokenUrl": "/token", "scopes": {}},
        "implicit": {"authorizationUrl": "/authorize", "scopes": {}},
    });
    let components = json!({
        "securitySchemes": {
            "oauth": {"type": "oauth2", "flows": flows},
            "session": {"type": "apiKey", "in": "cookie", "name": "session"},
        },
        "schemas": {"Login": {"type": "object", "required": ["user"], "properties": {
            "user": {"type": "string", "maxLength": 8},
            "password": {"type": "string", "writeOnly": true},
            "token": {"type": "string", "readOnly": true},
        }}},
    });
    let login = json!({"$ref": "#/components/schemas/Login"});
    let paths = json!({"/logins": {"post": {
        "operationId": "login",
        "security": [{"oauth": ["read"]}, {"session": []}],
        "parameters": [{"name": "trace", "in": "query", "schema": {"type": "string"}}],
        "requestBody": {"content": {"application/json": {"schema": login}, "text/plain": {"schema": {"type": "string"}}}},
        "responses": {
            "200": {"content": {"application/json": {"schema": login}}},
            "201": {},
            "404": {},
        },
    }}});
    assert_no_docs(&common::spec("3.2.0", &paths, &components));
}

/// An AsyncAPI description without prose generates no docs either: not on the socket methods of `Api`, the `Sender`
/// or the client.
#[test]
fn socket_docs_come_only_from_the_description() {
    let message = |name: &str| json!({"$ref": format!("#/components/messages/{name}")});
    let channel = |name: &str| json!({"$ref": format!("#/channels/{name}")});
    let id = json!({"type": "string"});
    let payload = json!({"type": "object", "required": ["id"], "properties": {"id": id}});
    assert_no_docs(&json!({
        "asyncapi": "3.1.0",
        "info": {"title": "Stock", "version": "1"},
        "servers": {"shop": {"host": "shop.example.com", "protocol": "wss", "security": [
            {"$ref": "#/components/securitySchemes/key"}, {"$ref": "#/components/securitySchemes/staff"}]}},
        "channels": {
            "watch": {"address": "/stock", "messages": {"watch": message("Watch")}},
            "levels": {"address": "/stock", "messages": {"level": message("Level")}},
        },
        "operations": {
            "watch": {"action": "receive", "channel": channel("watch"), "reply": {"channel": channel("levels")}},
            "level": {"action": "send", "channel": channel("levels")},
        },
        "components": {
            "securitySchemes": {
                "key": {"type": "httpApiKey", "name": "X-Key", "in": "header"},
                "staff": {"type": "oauth2", "flows": {"clientCredentials": {"tokenUrl": "/token", "availableScopes": {}}}},
            },
            "messages": {
                "Watch": {"payload": payload, "correlationId": {"location": "$message.payload#/id"}},
                "Level": {"payload": payload, "correlationId": {"location": "$message.payload#/id"}},
            },
        },
    }));
}

/// Asserts that no file generated from `doc` with the default options has a doc line.
fn assert_no_docs(doc: &serde_json::Value) {
    let made = common::generate(doc, &[], &crate::emit::Options::default()).unwrap_or_else(|d| panic!("{:?}", d.0));
    let docs: Vec<(&str, &str)> = made
        .files
        .iter()
        .flat_map(|(name, text)| text.lines().map(move |l| (name.as_str(), l.trim())))
        .filter(|(_, l)| l.starts_with("///") || l.starts_with("#[doc ="))
        .collect();
    assert!(docs.is_empty(), "{docs:#?}");
}

/// Generated code spells literals, derives and borrows as a person writes them: `0 =>`, `Clone, Copy, PartialEq` and
/// `match &self`.
#[test]
fn literals_and_derives_are_plain() {
    let key = |name: &str| json!({"type": "apiKey", "in": "header", "name": name});
    let ok = json!({"200": {"description": "a"}});
    let get = json!({"operationId": "a", "security": [{"key": []}, {"staff": []}, {"staff": []}], "responses": ok});
    let components = json!({
        "securitySchemes": {"key": key("X-Key"), "staff": key("X-Staff")},
        "schemas": {"Count": {"type": "integer", "minimum": 1}},
    });
    let doc = common::spec("3.2.0", &json!({"/a": {"get": get}}), &components);
    let files = common::generate(&doc, &[], &crate::emit::Options::default()).unwrap().files;
    let all: String = files.iter().map(|(_, text)| text.as_str()).collect();
    assert!(!all.contains("0usize"), "{all}");
    assert!(!all.contains("let resp = &self"), "{all}");
    assert!(all.contains("#[derive(Debug, Clone, Copy, PartialEq, Eq"), "{all}");
}

/// A client method whose codec does the whole request calls `Client::call` with it: the code around the codec is
/// written once.
#[test]
fn client_methods_share_one_call() {
    let get = |id: &str| json!({"get": {"operationId": id, "responses": {"200": {"description": "a"}}}});
    let doc = common::spec("3.2.0", &json!({"/a": get("a"), "/b": get("b")}), &json!({}));
    let client = common::generated(&doc, "client.rs");
    assert_eq!(client.matches("::honig::send(").count(), 1, "{client}");
    assert_eq!(client.matches("self.call(").count(), 2, "{client}");
}

/// An operation's module imports `http` once and refers to `http::StatusCode`. An operation without a value to send
/// has no `Params`.
#[test]
fn operation_modules_import_then_use_short_paths() {
    let get = json!({"get": {"operationId": "a", "responses": {"200": {"description": "a"}}}});
    let doc = common::spec("3.2.0", &json!({"/a": get}), &json!({}));
    let ops = common::generated(&doc, "operations.rs");
    let module = op_module(&ops, "a");
    assert!(module.contains("use ::honig::http;"), "{module}");
    assert!(module.contains("http::StatusCode::OK"), "{module}");
    assert!(!module.contains("::honig::http::"), "{module}");
    assert!(!module.contains("struct Params"), "{module}");
}

/// The index of the generated files gives each operation and type its kind, the line where it starts and the pointer
/// it comes from. The next item of the file starts after its last line.
#[test]
fn the_index_gives_each_type_and_operation_its_kind_line_and_pointer() {
    let paths = json!({ "/products/{id}": { "get": {
        "operationId": "getProduct",
        "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "integer" } }],
        "responses": { "200": { "description": "ok", "content": { "application/json": {
            "schema": { "$ref": "#/components/schemas/Product" } } } } },
    } } });
    let schemas = json!({ "schemas": {
        "Product": {
            "oneOf": [{ "$ref": "#/components/schemas/Jar" }, { "$ref": "#/components/schemas/Course" }],
            "discriminator": { "propertyName": "kind" },
        },
        "Jar": { "type": "object", "required": ["kind"], "properties": {
            "kind": { "const": "Jar" }, "sku": { "$ref": "#/components/schemas/Sku" },
            "origin": { "const": "shop" }, "size": { "type": "object", "properties": { "width": { "type": "integer" } } } } },
        "Course": { "type": "object", "required": ["kind"], "properties": {
            "kind": { "const": "Course" }, "grade": { "$ref": "#/components/schemas/Grade" },
            "origin": { "const": "shop" }, "size": { "type": "object", "properties": { "width": { "type": "integer" } } } } },
        "Sku": { "type": "string", "pattern": "^[A-Z]+$" },
        "Grade": { "type": "string", "enum": ["a", "b"] },
    } });
    let generated =
        common::generate(&common::spec("3.1.0", &paths, &schemas), &[], &crate::emit::Options::default()).unwrap();
    let found: Vec<String> = generated
        .items
        .iter()
        .map(|i| format!("{} {:?} {} {}", i.file, i.kind, i.name, i.pointer.as_ref().map_or("-", Pointer::as_str)))
        .collect();
    for want in [
        "operations.rs Operation get_product /paths/~1products~1{id}/get",
        "types.rs Union Product /components/schemas/Product",
        "types.rs Struct Jar /components/schemas/Jar",
        "types.rs Newtype Sku /components/schemas/Sku",
        "types.rs Enum Grade /components/schemas/Grade",
        "types.rs Struct JarOrigin /components/schemas/Jar/properties/origin",
        "types.rs Alias CourseSize /components/schemas/Course/properties/size",
    ] {
        assert!(found.iter().any(|f| f == want), "no {want} in {found:#?}");
    }
    // A constant alias comes in by `use`: it has no item of its own.
    assert!(!found.iter().any(|f| f.contains(" CourseOrigin ")), "{found:#?}");
    for (i, item) in generated.items.iter().enumerate() {
        let lines: Vec<&str> = common::file(&generated.files, &item.file).lines().collect();
        let block = lines[item.line - 1..item.end].join("\n");
        let first = lines[item.line - 1];
        let starts = ["///", "#[", "pub ", "::honig::object!"];
        assert!(starts.iter().any(|s| first.starts_with(s)), "{} starts at {first:?}", item.name);
        let declares = [
            format!("mod {} ", item.name),
            format!("struct {}", item.name),
            format!("enum {} ", item.name),
            format!("type {} ", item.name),
        ];
        assert!(declares.iter().any(|d| block.contains(d.as_str())), "{} is not in\n{block}", item.name);
        let last = lines[item.end - 1];
        assert!(last.starts_with('}') || last.ends_with(';'), "{} ends at {last:?}", item.name);
        if let Some(next) = generated.items.get(i + 1).filter(|n| n.file == item.file) {
            assert!(item.end < next.line, "{} overlaps {}", item.name, next.name);
        }
    }
}
