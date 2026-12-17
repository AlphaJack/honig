//! Spec rules whose violation is silent. The generated client and server
//! agree with each other and compile but differ
//! from what the `OpenAPI` specification says. Each test cites the rule.
//! Fast because it generates in memory and compiles nothing.

use super::common;

use crate::emit::Options;
use crate::ir::http::HeaderCodec;
use crate::ir::types::{Int, Leaf, Ty};
use serde_json::{Value, json};

/// The options of a crate with a client and no server and no tests.
fn client_only() -> Options {
    Options { server: None, tests: false, ..Options::default() }
}

fn doc(paths: &Value, components: &Value) -> Value {
    common::spec("3.2.0", paths, components)
}

fn server_of(d: &Value) -> String {
    common::file(&common::generate(d, &[], &Options::default()).unwrap().files, "server.rs").to_owned()
}

fn operations_of(d: &Value) -> String {
    common::file(&common::generate(d, &[], &Options::default()).unwrap().files, "operations.rs").to_owned()
}

/// The `security` of every `OperationSpec` of a generated server without whitespace. A shared `ops::SECURITY_<n>`
/// is shown as `operations.rs` declares it.
fn security_consts(files: &[(String, String)]) -> Vec<String> {
    let (server, ops) =
        (common::squash(common::file(files, "server.rs")), common::squash(common::file(files, "operations.rs")));
    let value = |name: &str| {
        let decl = format!("pubconst{name}:&[&[Requirement]]=");
        ops.split_once(&decl).and_then(|(_, rest)| rest.split_once(';')).expect("declared").0.to_owned()
    };
    // `security` is the first member that an `OperationSpec` sets; one without it has none.
    server
        .split("OperationSpec=")
        .skip(1)
        .map(|rest| {
            rest.strip_prefix("OperationSpec{security:").and_then(|r| r.split_once(',')).map_or("&[]", |(s, _)| s)
        })
        .map(|s| s.strip_prefix("ops::").map_or_else(|| s.to_owned(), value))
        .collect()
}

/// Does a `security` value let a request without credentials through?
/// That is the empty list or an empty alternative.
fn is_public(security: &str) -> bool {
    security == "&[]" || security.starts_with("&[&[]") || security.contains(",&[],") || security.contains(",&[]]")
}

fn bearer() -> Value {
    json!({"securitySchemes": {"local": {"type": "http", "scheme": "bearer"}}})
}

fn secured_op(security: &Value) -> Value {
    json!({"/a": {"get": {"operationId": "a", "security": security, "responses": {"204": {"description": "ok"}}}}})
}

// Security Requirement Object (3.2): keys are component names or URIs.

#[test]
fn security_scheme_named_by_local_uri_is_enforced() {
    for key in ["#/components/securitySchemes/local", "https://example.com/api#/components/securitySchemes/local"] {
        let mut d = doc(&secured_op(&json!([{key: []}])), &bearer());
        d["$self"] = json!("https://example.com/api");
        let consts = security_consts(&common::generate(&d, &[], &Options::default()).unwrap().files);
        assert_eq!(consts, [r#"&[&[(Scheme::Bearer("local"),&[])]]"#], "{key}");
    }
}

/// A requirement that lists a scheme by its name and by its URI has one entry too many: renaming one would replace the
/// scopes of the other.
#[test]
fn a_scheme_listed_by_name_and_by_uri_fails_generation() {
    let components = json!({"securitySchemes": {"oauth": {"type": "oauth2", "flows": {"implicit": {
        "authorizationUrl": "https://example.com/auth", "scopes": {"read": "r", "write": "w"}}}}}});
    let uri = "#/components/securitySchemes/oauth";
    for security in [json!([{"oauth": ["write"], uri: []}]), json!([{uri: [], "oauth": ["write"]}])] {
        let err = common::generate(&doc(&secured_op(&security), &components), &[], &Options::default())
            .expect_err("must refuse");
        let at: Vec<&str> = err.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(at.len(), 1, "one error and no unresolved key left behind: {security}: {:#?}", err.0);
        assert!(at[0].contains("one scheme with different scopes"), "{security}: {:#?}", err.0);
    }
}

#[test]
fn security_scheme_named_by_external_uri_is_bundled_and_enforced() {
    let other =
        json!({"components": {"securitySchemes": {"partner": {"type": "apiKey", "in": "header", "name": "X-Key"}}}});
    let d = doc(&secured_op(&json!([{"other.json#/components/securitySchemes/partner": []}])), &json!({}));
    let files = common::generate(&d, &[("other.json", &other)], &Options::default()).expect("generates").files;
    let consts = security_consts(&files);
    assert_eq!(consts, [r#"&[&[(Scheme::ApiKey("partner",KeyIn::Header,"X-Key"),&[])]]"#]);
}

#[test]
fn unresolvable_security_scheme_fails_generation() {
    let d = doc(&secured_op(&json!([{"missing.json#/components/securitySchemes/x": []}])), &bearer());
    let err = common::generate(&d, &[], &Options::default()).expect_err("must refuse");
    assert!(err.iter().any(|d| d.message.contains("does not resolve")), "{:#?}", err.0);
    common::generate(&d, &[], &client_only()).expect_err("a client would not send the credential");
}

/// Every combination of known names, URIs, unknown names, AND, OR and
/// `{}`. An operation is public only when the description makes it public.
#[test]
fn no_security_shape_turns_a_secured_operation_public() {
    let names = ["local", "#/components/securitySchemes/local", "ghost", "#/components/securitySchemes/ghost"];
    let mut shapes: Vec<Value> = vec![];
    for a in names {
        shapes.push(json!([{a: []}]));
        shapes.push(json!([{a: []}, {}]));
        for b in names {
            shapes.push(json!([{a: [], b: []}]));
            shapes.push(json!([{a: []}, {b: []}]));
        }
    }
    for security in &shapes {
        let d = doc(&secured_op(security), &bearer());
        let optional = security.as_array().unwrap().iter().any(|r| r.as_object().unwrap().is_empty());
        match common::generate(&d, &[], &Options::default()) {
            Ok(g) => {
                let consts = security_consts(&g.files);
                assert_eq!(consts.len(), 1);
                assert_eq!(is_public(&consts[0]), optional, "{security} generated {}", consts[0]);
            }
            Err(e) => assert!(security.to_string().contains("ghost"), "{security} refused: {:#?}", e.0),
        }
    }
}

/// A `security` that is not a list cannot be told apart from a missing one: a bare `security:` in YAML would make an
/// operation public under a root requirement.
#[test]
fn a_security_that_is_not_a_list_fails_generation() {
    let op =
        json!({"/a": {"get": {"operationId": "a", "security": null, "responses": {"204": {"description": "ok"}}}}});
    let mut v32 = doc(&op, &bearer());
    v32["security"] = json!([{"local": []}]);
    let v20 = json!({"swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": op,
        "securityDefinitions": {"local": {"type": "apiKey", "in": "header", "name": "K"}}, "security": [{"local": []}]});
    for (name, d) in [("sec-null-32", v32), ("sec-null-20", v20)] {
        let err = common::generate(&d, &[], &Options::default()).expect_err(name);
        assert!(err.iter().any(|d| d.pointer.as_str() == "/paths/~1a/get/security"), "{name}: {:#?}", err.0);
    }
}

/// Two URLs of one callback with one method are routed to the first: a public one in front of a secured one would
/// answer for both. Callbacks of two operations are two servers, each with its own security.
#[test]
fn two_urls_of_one_callback_and_method_fail_generation() {
    let post = |security: Value| json!({"post": {"security": security, "responses": {"204": {"description": "ok"}}}});
    let callback = json!({"done": {"{$request.body#/url}": post(json!([])), "{$request.body#/other}": post(json!([{"local": []}]))}});
    let op = json!({"operationId": "a", "callbacks": callback, "responses": {"204": {"description": "ok"}}});
    let paths = json!({"/a": {"get": op}});
    let err = common::generate(&doc(&paths, &bearer()), &[], &Options::default()).expect_err("must refuse");
    assert!(err.iter().any(|d| d.message.contains("also described by")), "{:#?}", err.0);
    let client = client_only();
    common::generate(&doc(&paths, &bearer()), &[], &client).expect_err("a client fails too");
}

/// A description with an unknown field generates nothing: `securty` on an operation, so the operation would be
/// served without the requirement that its author meant.
#[test]
fn a_description_with_an_unknown_field_fails_generation() {
    let get = |extra: (&str, Value)| {
        let mut op = json!({"operationId": "a", "responses": {"204": {"description": "ok"}}});
        op[extra.0] = extra.1;
        json!({"/a": {"get": op}})
    };
    let local = json!([{"local": []}]);
    let mut root = doc(&get(("securty", local.clone())), &bearer());
    root["security"] = local.clone();
    let mut capital = doc(&get(("x-ok", json!(1))), &bearer());
    capital["Security"] = local.clone();
    let mut item = doc(&get(("x-ok", json!(1))), &bearer());
    item["paths"]["/a"]["security"] = local;
    for (d, ptr) in [(root, "/paths/~1a/get/securty"), (capital, "/Security"), (item, "/paths/~1a/security")] {
        let err = common::generate(&d, &[], &Options::default()).expect_err(ptr);
        assert!(err.iter().any(|d| d.pointer.as_str() == ptr), "{ptr}: {:#?}", err.0);
        let client = client_only();
        common::generate(&d, &[], &client).expect_err("a client fails too");
    }
}

/// Two component names that are one name in Rust are both valid: the later in sorted order is numbered, with a warning
/// at its pointer. A reorder of the components renames nothing.
#[test]
fn two_components_of_one_rust_name_are_numbered_in_sorted_order() {
    let code = json!({"type": "object", "properties": {"code": {"type": "integer"}}});
    let text = json!({"type": "object", "properties": {"text": {"type": "string"}}});
    for components in
        [json!({"schemas": {"Error": code, "error": text}}), json!({"schemas": {"error": text, "Error": code}})]
    {
        let generated = common::generate(&doc(&json!({}), &components), &[], &Options::default()).unwrap();
        let types = common::file(&generated.files, "types.rs");
        let body =
            |name: &str| types.split(&format!("pub struct {name} {{")).nth(1).unwrap().split('}').next().unwrap();
        assert!(body("Error").contains("pub code:") && body("Error2").contains("pub text:"), "{types}");
        let warned = generated.diagnostics.iter().filter(|d| d.pointer.as_str() == "/components/schemas/error").count();
        assert_eq!(warned, 1, "{:#?}", generated.diagnostics.0);
    }
}

/// Two operations that are one item in Rust are numbered in the sorted order of their `operationId`s, so a reorder
/// of the paths never makes `delete_user` delete from the archive. The numbered one warns.
#[test]
fn two_operations_of_one_rust_item_are_numbered_in_sorted_order() {
    let ok = json!({"204": {"description": "ok"}});
    let params = json!([{"in": "path", "name": "id", "required": true, "schema": {"type": "string"}}]);
    let live = json!({"delete": {"operationId": "delete-user", "parameters": params, "responses": ok}});
    let archive = json!({"delete": {"operationId": "deleteUser", "parameters": params, "responses": ok}});
    let first = json!({"/live/users/{id}": live, "/archive/users/{id}": archive});
    let second = json!({"/archive/users/{id}": archive, "/live/users/{id}": live});
    for paths in [first, second] {
        let generated = common::generate(&doc(&paths, &json!({})), &[], &Options::default()).unwrap();
        let warnings: Vec<_> = generated.diagnostics.iter().filter(|d| d.message.contains("same item")).collect();
        let [warning] = warnings.as_slice() else { panic!("{warnings:#?}") };
        assert_eq!(warning.pointer.as_str(), "/paths/~1live~1users~1{id}/delete");
        assert!(warning.message.contains("it is `delete_user2`"), "{}", warning.message);
    }
}

/// OAS 3.2 Paths Object: "Templated paths with the same hierarchy but different templated names MUST NOT exist as they
/// are identical." Both would map one URL to two operations and the first would answer every request, also for the
/// secured one: `generate` fails for a client and a server. A template that repeats a variable fails the same way.
#[test]
fn two_templated_paths_that_are_the_same_fail_generation() {
    let op = |id: &str, var: &str, security: &Value| {
        json!({"get": {"operationId": id, "security": security,
            "parameters": [{"in": "path", "name": var, "required": true, "schema": {"type": "string"}}],
            "responses": {"204": {"description": "ok"}}}})
    };
    let same = json!({"/a/{x}": op("get_a_x", "x", &json!([])), "/a/{y}": op("get_a_y", "y", &json!([{"local": []}]))});
    let repeated = json!({"/a/{x}/b/{x}": op("get_a_x_b", "x", &json!([]))});
    for (name, paths, pointer) in
        [("same-template", same, "/paths/~1a~1{y}"), ("repeated-variable", repeated, "/paths/~1a~1{x}~1b~1{x}")]
    {
        for options in [Options::default(), client_only()] {
            let err = common::generate(&doc(&paths, &bearer()), &[], &options).expect_err(name);
            assert!(err.iter().any(|d| d.pointer.as_str() == pointer), "{name}: {:#?}", err.0);
        }
    }
}

/// Any error of the description fails `generate`, for a client and a server: code from it would differ from what it
/// says. A path variable that no parameter declares is one.
#[test]
fn any_error_fails_generation() {
    let paths = json!({"/a/{x}": {"get": {"operationId": "a", "responses": {"204": {"description": "ok"}}}}});
    for options in [Options::default(), client_only()] {
        let err = common::generate(&doc(&paths, &json!({})), &[], &options).expect_err("an error stops generation");
        assert!(err.iter().any(|d| d.pointer.as_str() == "/paths/~1a~1{x}/get"), "{:#?}", err.0);
    }
}

/// `generate` reports every error in one run: a check that finds one does not hide the others.
#[test]
fn every_error_is_reported_in_one_run() {
    let op =
        json!({"/a": {"get": {"operationId": "a", "security": null, "responses": {"204": {"description": "ok"}}}}});
    let components = json!({"schemas": {"Range": {"type": "integer", "minimum": 5, "maximum": 1}}});
    let err = common::generate(&doc(&op, &components), &[], &Options::default()).expect_err("two errors");
    let at = |p: &str| err.iter().any(|d| d.pointer.as_str().starts_with(p));
    assert!(at("/paths/~1a/get/security") && at("/components/schemas/Range"), "{:#?}", err.0);
}

/// A keyword that generated code would drop fails generation at its pointer: a `$ref` that does not resolve, an
/// unknown `type` and a path parameter missing from its path.
#[test]
fn a_keyword_that_would_lose_its_meaning_fails_generation() {
    let schema = |s: Value| doc(&json!({}), &json!({"schemas": {"S": s}}));
    let stray = json!({"/a": {"get": {"operationId": "a", "responses": {"204": {"description": "ok"}},
        "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}]}}});
    for (d, at) in [
        (
            schema(json!({"properties": {"a": {"$ref": "#/components/schemas/Gone"}}})),
            "/components/schemas/S/properties/a",
        ),
        (schema(json!({"type": "text"})), "/components/schemas/S/type"),
        (doc(&stray, &json!({})), "/paths/~1a/get"),
    ] {
        let err = common::generate(&d, &[], &Options::default()).expect_err(at);
        assert!(err.iter().any(|d| d.pointer.as_str().starts_with(at)), "{at}: {:#?}", err.0);
    }
    // A 3.1 `nullable` is an unknown keyword, valid and ignored: a warning says that it allows no `null`.
    let mut nullable = schema(json!({"type": "string", "nullable": true}));
    nullable["openapi"] = json!("3.1.0");
    let made = common::generate(&nullable, &[], &Options::default());
    let made = made.expect("a valid description generates");
    assert!(
        made.diagnostics.iter().any(|d| d.pointer.as_str() == "/components/schemas/S/nullable"),
        "{:#?}",
        made.diagnostics
    );
}

/// A `oneOf` of two open objects that no keyword tells apart cannot tell which branch `{amount: 5}` is: a warning at
/// the `oneOf`. A required property of one that the other lacks separates them.
#[test]
fn a_one_of_whose_objects_cannot_be_told_apart_is_a_warning() {
    let card = |required: Value| json!({"type": "object", "required": required, "properties": {"amount": {"type": "integer"}, "last4": {"type": "string"}}});
    let bank = json!({"type": "object", "required": ["amount"], "properties": {"amount": {"type": "integer"}, "iban": {"type": "string"}}});
    let payment = json!({"oneOf": [{"$ref": "#/components/schemas/Card"}, {"$ref": "#/components/schemas/Bank"}]});
    for (required, fine) in [(json!(["amount"]), false), (json!(["amount", "last4"]), true)] {
        let d = doc(&json!({}), &json!({"schemas": {"Payment": payment, "Card": card(required), "Bank": bank}}));
        let made = common::generate(&d, &[], &Options::default()).expect("a valid description generates");
        let warned = made.diagnostics.iter().any(|d| d.pointer.as_str() == "/components/schemas/Payment/oneOf");
        assert_eq!(warned, !fine, "a required last4 tells them apart: {:#?}", made.diagnostics);
    }
}

/// Discriminated branches that only an unpinned tag tells apart both match `{kind: "candle"}`, which `oneOf` then
/// refuses: a warning says so. It does not say that every value is refused: `{kind: "jar", glass: 5}` fits only
/// `Candle`. A required property of one keeps them apart, and the unpinned tag is still a warning.
#[test]
fn discriminated_branches_that_only_an_unpinned_tag_separates_are_a_warning() {
    let candle = json!({"type": "object", "required": ["kind"], "properties": {"kind": {"type": "string"}}});
    let jar = |required: Value| {
        json!({"type": "object", "required": required,
            "properties": {"kind": {"type": "string"}, "glass": {"type": "boolean"}}})
    };
    let items = json!({"oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
        "discriminator": {"propertyName": "kind"}});
    for (jar, fine) in [(jar(json!(["kind"])), false), (jar(json!(["kind", "glass"])), true)] {
        let d = doc(&json!({}), &json!({"schemas": {"Item": items, "Candle": candle, "Jar": jar}}));
        let made = common::generate(&d, &[], &Options::default()).expect("a valid description generates");
        let only_tag = made.diagnostics.iter().any(|d| {
            d.message.contains("differ only by `kind`") && d.message.contains("refuses a value that fits both")
        });
        assert_eq!(only_tag, !fine, "a required `glass` tells them apart: {:#?}", made.diagnostics);
        assert!(
            made.diagnostics.iter().any(|d| d.pointer.as_str() == "/components/schemas/Item/oneOf"),
            "a warning either way"
        );
    }
}

/// JSON Schema 2020-12 section 8.2.2: an anchor belongs to its schema resource. Two resources may each declare
/// `$anchor: x`, and `#x` in each finds its own. Two `$anchor: x` in one resource are an error: neither would win.
#[test]
fn anchors_belong_to_their_resource() {
    let resource = |id: &str, t: &str| {
        json!({"$id": format!("https://example.com/{id}"), "type": "object", "required": ["v"],
            "properties": {"v": {"$ref": "#x"}}, "$defs": {"X": {"$anchor": "x", "type": t}}})
    };
    let d = doc(&json!({}), &json!({"schemas": {"A": resource("a", "string"), "B": resource("b", "integer")}}));
    let types = common::file(&common::generate(&d, &[], &Options::default()).unwrap().files, "types.rs").to_owned();
    let field = |name: &str| {
        let (_, rest) = types.split_once(&format!("pub struct {name} {{")).expect(name);
        common::squash(rest.split_once('}').expect("its end").0)
    };
    assert!(field("A").contains("pubv:String") && field("B").contains("pubv:i64"), "{types}");
    let twice = json!({"$defs": {"P": {"$anchor": "y", "type": "string"}, "Q": {"$anchor": "y", "type": "integer"}}});
    let err = common::generate(&doc(&json!({}), &json!({"schemas": {"C": twice}})), &[], &Options::default())
        .expect_err("two anchors y");
    assert!(err.iter().any(|d| d.message.contains("`y`")), "{:#?}", err.0);
}

/// A limit beside `x-rust-type` runs on the JSON value before your type parses it: a field of that type decodes
/// through the generated check.
#[test]
fn a_limit_beside_a_type_of_yours_is_checked() {
    let schemas = json!({"schemas": {"Cents": {"type": "integer", "maximum": 100, "x-rust-type": "i64"},
        "Wallet": {"type": "object", "properties": {"cents": {"$ref": "#/components/schemas/Cents"}}}}});
    let made = common::generate(&doc(&json!({}), &schemas), &[], &Options::default());
    let types = common::squash(common::file(&made.expect("a valid description generates").files, "types.rs"));
    assert!(types.contains("implformats::CheckforCentsLimits"), "{types}");
    assert!(types.contains("formats::Json<super::types::CentsLimits>"), "{types}");
}

/// An `x-rust-type` that Honig cannot use is a warning at its pointer, never dropped in silence: a path with generics
/// and one on an inline property.
#[test]
fn an_unused_type_of_yours_is_a_warning() {
    let own = |at: &str, schemas: Value| {
        let made = common::generate(&doc(&json!({}), &schemas), &[], &Options::default());
        let made = made.expect("a valid description generates");
        assert!(made.diagnostics.iter().any(|d| d.pointer.as_str() == at), "{at}: {:#?}", made.diagnostics);
    };
    let text = json!({"type": "string", "x-rust-type": "std::sync::Arc<str>"});
    let holder = json!({"type": "object", "properties": {"t": {"$ref": "#/components/schemas/Text"}}});
    own("/components/schemas/Text/x-rust-type", json!({"schemas": {"Text": text, "Holder": holder}}));
    let inline = json!({"type": "object", "properties": {"t": {"type": "string", "x-rust-type": "crate::Text"}}});
    own("/components/schemas/Holder/properties/t/x-rust-type", json!({"schemas": {"Holder": inline}}));
}

/// Each limit beside `x-rust-type` is checked, not only `maximum`: lengths, `pattern`, every bound, `multipleOf`, item
/// and property counts and `uniqueItems`. A limit left out would let a value of yours through unchecked.
#[test]
fn every_limit_beside_a_type_of_yours_is_checked() {
    let cases = [
        (json!({"type": "string", "minLength": 2}), "check_len(", "Some(2),None,Counted::Characters"),
        (json!({"type": "string", "maxLength": 9}), "check_len(", "None,Some(9),Counted::Characters"),
        (json!({"type": "string", "pattern": "^a"}), "check_pattern(", "Pattern::new(\"^a\")"),
        (json!({"type": "integer", "minimum": 1}), "check_decimal_range(", "min:Some(\"1\")"),
        (json!({"type": "integer", "exclusiveMinimum": 1}), "check_decimal_range(", "exclusive_min:Some(\"1\")"),
        (json!({"type": "integer", "exclusiveMaximum": 9}), "check_decimal_range(", "exclusive_max:Some(\"9\")"),
        (json!({"type": "integer", "multipleOf": 5}), "check_multiple_text(", "\"5\""),
        (
            json!({"type": "array", "items": {"type": "string"}, "minItems": 1}),
            "check_len(",
            "Some(1),None,Counted::Items",
        ),
        (
            json!({"type": "array", "items": {"type": "string"}, "maxItems": 3}),
            "check_len(",
            "None,Some(3),Counted::Items",
        ),
        (json!({"type": "array", "items": {"type": "string"}, "uniqueItems": true}), "check_unique(", "check_unique("),
        (json!({"type": "object", "minProperties": 1}), "check_len(", "Some(1),None,Counted::Properties"),
        (json!({"type": "object", "maxProperties": 3}), "check_len(", "None,Some(3),Counted::Properties"),
    ];
    for (mut schema, check, argument) in cases {
        schema["x-rust-type"] = json!("crate::Mine");
        let holder = json!({"type": "object", "properties": {"m": {"$ref": "#/components/schemas/Mine"}}});
        let schemas = json!({"schemas": {"Mine": schema.clone(), "Holder": holder}});
        let made = common::generate(&doc(&json!({}), &schemas), &[], &Options::default());
        let types = common::file(&made.expect("a valid description generates").files, "types.rs").to_owned();
        let limits = types.split_once("for MineLimits").map(|(_, rest)| rest).unwrap_or_default();
        let limits = common::squash(limits.split_once("\n}\n").map_or(limits, |(body, _)| body));
        assert!(limits.contains(check) && limits.contains(argument), "{schema}: {types}");
    }
}

/// What `unevaluatedProperties` sees is followed `MAX_SCHEMA_DEPTH` deep through every keyword that it evaluates
/// (`allOf`, `anyOf`, `if`, `then`, `else`, `dependentSchemas`, `$ref`). Deeper, a warning says the schema is not checked.
#[test]
fn unevaluated_properties_past_the_depth_limit_warn_through_every_keyword() {
    let wrap = |keyword: &str, x: Value| match keyword {
        "if" => json!({"if": x}),
        "then" => json!({"if": true, "then": x}),
        "else" => json!({"if": true, "else": x}),
        "dependentSchemas" => json!({"dependentSchemas": {"kind": x}}),
        other => json!({other: [x]}),
    };
    let inner = json!({"properties": {"deep": {"type": "string"}}});
    let mut cases: Vec<(&str, Value)> = ["allOf", "anyOf", "if", "then", "else", "dependentSchemas"]
        .into_iter()
        .map(|keyword| {
            let nested = (0..9).fold(inner.clone(), |x, _| wrap(keyword, x));
            let s = json!({"type": "object", "allOf": [nested], "unevaluatedProperties": false});
            (keyword, json!({"schemas": {"S": s}}))
        })
        .collect();
    let mut chain = serde_json::Map::new();
    for i in 0..9 {
        chain.insert(format!("R{i}"), json!({"$ref": format!("#/components/schemas/R{}", i + 1)}));
    }
    chain.insert("R9".into(), inner);
    chain.insert(
        "S".into(),
        json!({"type": "object", "$ref": "#/components/schemas/R0", "unevaluatedProperties": false}),
    );
    cases.push(("$ref", json!({"schemas": chain})));
    for (keyword, schemas) in cases {
        let made = common::generate(&doc(&json!({}), &schemas), &[], &Options::default());
        let made = made.expect("a valid description generates");
        let warned =
            made.diagnostics.iter().any(|d| d.message.contains("does not check this schema: unevaluatedProperties"));
        assert!(warned, "{keyword}: {:#?}", made.diagnostics);
    }
}

/// A link expression `$response.body#/idd` that reaches no property of the response body is always absent: a warning
/// at the link. A pointer to a declared property, to a name that an open object keeps, or to an item of an array needs
/// none.
#[test]
fn a_link_pointer_that_reaches_nothing_is_a_warning() {
    let param = json!({"in": "path", "name": "id", "required": true, "schema": {"type": "string"}});
    let product = json!({"type": "object", "properties": {"id": {"type": "string"}}});
    let paths = |body: &Value, pointer: &str| {
        json!({"/start": {"get": {"operationId": "start", "responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": body}},
            "links": {"next": {"operationId": "get_item", "parameters": {"id": format!("$response.body#{pointer}")}}}}}}},
            "/items/{id}": {"get": {"operationId": "get_item", "parameters": [param],
            "responses": {"204": {"description": "ok"}}}}})
    };
    let warned = |body: &Value, pointer: &str| {
        let made = common::generate(&doc(&paths(body, pointer), &json!({})), &[], &Options::default())
            .expect("a valid description generates");
        made.diagnostics.iter().any(|d| d.pointer.as_str().ends_with("/links/next/parameters/id"))
    };
    assert!(!warned(&product, "/id"), "a declared property");
    assert!(warned(&product, "/idd"), "no property idd");
    let open = json!({"type": "object", "properties": {"id": {"type": "string"}}, "additionalProperties": true});
    assert!(!warned(&open, "/idd"), "an open object keeps idd");
    let list = json!({"type": "array", "items": product});
    assert!(!warned(&list, "/0/id"), "a property of an item");
    assert!(warned(&list, "/0/idd"), "no property idd of an item");
    assert!(warned(&list, "/first/id"), "no index first");
}

/// A length on a `format: byte` field generates a check of its base64 text.
#[test]
fn a_length_on_base64_bytes_is_checked() {
    let d = doc(&json!({}), &json!({"schemas": {"Token": {"type": "string", "format": "byte", "maxLength": 8}}}));
    let made = common::generate(&d, &[], &Options::default());
    let types = common::file(&made.expect("a valid description generates").files, "types.rs").to_owned();
    assert!(types.contains("check_len("), "{types}");
}

/// A valid schema whose keywords no generated check covers still generates: a warning names what goes unchecked. A
/// keyword of another kind than the `type` passes every value and needs no check at all.
#[test]
fn a_schema_that_no_check_enforces_is_a_warning() {
    let generated = |s: Value| {
        let d = doc(&json!({}), &json!({"schemas": {"S": s}}));
        let made = common::generate(&d, &[], &Options::default());
        made.expect("a valid description generates").diagnostics
    };
    let vacuous = generated(json!({"type": "string", "patternProperties": {"^a": {}}}));
    assert!(vacuous.is_empty(), "{vacuous:#?}");
    let dynamic = generated(json!({"$dynamicAnchor": "m", "type": "object", "allOf": [{"$dynamicRef": "#m"}],
        "properties": {"x": {}}, "unevaluatedProperties": false}));
    assert!(
        dynamic.iter().any(|d| d.message.contains("does not check this schema: unevaluatedProperties")),
        "{dynamic:#?}"
    );
}

/// Media types that give one variant name are numbered in the sorted order of the types: a reorder of `content`
/// changes no name.
#[test]
fn a_reorder_of_media_types_changes_no_variant() {
    let variants = |flip: bool| {
        let (plain, charset) = (json!({"schema": {"type": "string"}}), json!({"schema": {"type": "string"}}));
        let content = if flip {
            json!({"text/plain; charset=utf-8": charset, "text/plain": plain})
        } else {
            json!({"text/plain": plain, "text/plain; charset=utf-8": charset})
        };
        let paths = json!({"/a": {"post": {"operationId": "a", "requestBody": {"content": content},
            "responses": {"204": {"description": "ok"}}}}});
        let (api, diags) = common::build(&doc(&paths, &json!({})), &[]);
        assert!(diags.is_empty(), "{diags:?}");
        let body = api.http.operations[0].body.as_ref().expect("a body");
        let mut out: Vec<(String, String)> =
            body.contents.iter().map(|c| (c.media.clone(), c.variant.words().join("_"))).collect();
        out.sort();
        out
    };
    assert_eq!(variants(false), variants(true));
}

/// Two scopes that are one variant of the scope enum fail generation: numbered by their place in the sorted list, an
/// added scope would rename the others and a `verify_` method would grant another scope than it names.
#[test]
fn two_scopes_of_one_variant_fail_generation() {
    let components = json!({"securitySchemes": {"oauth": {"type": "oauth2", "flows": {"implicit": {
        "authorizationUrl": "https://example.com/auth", "scopes": {"read:user": "a", "read_user": "b"}}}}}});
    let d = doc(&secured_op(&json!([{"oauth": ["read:user"]}])), &components);
    let err = common::generate(&d, &[], &Options::default()).expect_err("must refuse");
    let at = "/components/securitySchemes/oauth/flows/implicit/scopes/read_user";
    assert!(err.iter().any(|d| d.pointer.as_str() == at), "the second scope: {:#?}", err.0);
}

/// A schema that no value of its type meets generates a type that refuses every value: `generate` fails and points at
/// the schema.
#[test]
fn a_schema_that_no_value_meets_fails_generation() {
    let schemas = [
        ("Price", json!({"type": "integer", "minimum": 10, "maximum": 5})),
        ("Name", json!({"type": "string", "minLength": 5, "maxLength": 2})),
        ("Tags", json!({"type": "array", "items": {"type": "string"}, "minItems": 3, "maxItems": 1})),
    ];
    for (name, schema) in schemas {
        let err = common::generate(&doc(&json!({}), &json!({"schemas": {name: schema}})), &[], &Options::default())
            .expect_err(name);
        let at = format!("/components/schemas/{name}");
        assert!(err.iter().any(|d| d.pointer.as_str() == at), "{name}: {:#?}", err.0);
    }
}

/// `x-enum-varnames` pairs names with values by position: a list of another length gives a value the name of
/// another, and an edit of the `enum` alone shifts every meaning.
#[test]
fn enum_names_of_another_length_fail_generation() {
    let enums =
        |names: Value| json!({"schemas": {"Level": {"type": "integer", "enum": [1, 2, 3], "x-enum-varnames": names}}});
    for names in [json!(["Low", "High"]), json!(["Low", "Mid", "High", "Max"]), json!(["Low", 2, "High"])] {
        let err = common::generate(&doc(&json!({}), &enums(names)), &[], &Options::default()).expect_err("must fail");
        assert!(err.iter().any(|d| d.pointer.as_str() == "/components/schemas/Level/x-enum-varnames"), "{:#?}", err.0);
    }
    common::generate(&doc(&json!({}), &enums(json!(["Low", "Mid", "High"]))), &[], &Options::default())
        .expect("one name for each value generates");
}

/// A name in `operations` that no operation has fails generation: it would give an empty module. The counts are of the
/// operations that stay and the types that they reach.
#[test]
fn an_unknown_operation_id_fails_generation() {
    let ok = json!({"204": {"description": "ok"}});
    let order = json!({"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}}});
    let paths = json!({"/a": {"get": {"operationId": "getA", "responses": ok}},
        "/b": {"get": {"operationId": "getB", "responses": order}}});
    let schemas = json!({"schemas": {
        "Order": {"type": "object", "properties": {"lines": {"type": "array", "items": {"$ref": "#/components/schemas/Line"}}}},
        "Line": {"type": "object", "properties": {"sku": {"type": "string"}}}}});
    let only = |names: &[&str]| Options {
        operations: Some(crate::settings::Selection {
            ids: names.iter().map(|n| (*n).to_owned()).collect(),
            ..crate::settings::Selection::default()
        }),
        ..Options::default()
    };
    let err = common::generate(&doc(&paths, &schemas), &[], &only(&["getA", "getZ"])).expect_err("must fail");
    assert!(err.iter().any(|d| d.message.contains("`getZ`")), "{:#?}", err.0);
    let listed = common::generate(&doc(&paths, &schemas), &[], &only(&["getA"])).expect("generates");
    assert_eq!((listed.operations, listed.types), (1, 0), "the counts are after the filter");
    let all = common::generate(&doc(&paths, &schemas), &[], &Options::default()).expect("generates");
    assert_eq!((all.operations, all.types), (2, 2));
}

/// A module filtered with `operations` warns only about what it keeps: a schema that only a left-out operation reaches
/// gets no warning.
#[test]
fn a_filtered_module_warns_only_about_what_it_keeps() {
    let shelf = json!({"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Shelf"}}}}});
    let paths = json!({"/a": {"get": {"operationId": "getA", "responses": {"204": {"description": "ok"}}}},
        "/b": {"get": {"operationId": "getB", "responses": shelf}}});
    let schemas = json!({"schemas": {"Shelf": {"type": "array", "items": {"type": "string"}, "default": 5}}});
    let warned = |names: Option<Vec<String>>| {
        let selection = names.map(|ids| crate::settings::Selection { ids, ..crate::settings::Selection::default() });
        let opts = Options { operations: selection, ..Options::default() };
        let made = common::generate(&doc(&paths, &schemas), &[], &opts).expect("generates");
        made.diagnostics.iter().any(|d| d.pointer.as_str().starts_with("/components/schemas/Shelf"))
    };
    assert!(warned(None));
    assert!(warned(Some(vec!["getB".to_owned()])));
    assert!(!warned(Some(vec!["getA".to_owned()])));
}

/// A key of `derives` that names no generated type fails generation: after a rename of a schema the derive (a marker
/// such as a zeroize derive) would vanish without a word. `*` and a type's name stay valid.
#[test]
fn a_derives_key_that_names_no_type_fails_generation() {
    let schema = json!({"type": "object", "properties": {"id": {"type": "string"}}});
    let with = |key: &str| {
        let mut opts = Options::default();
        opts.rust.derives = vec![(key.to_owned(), vec!["Hash".to_owned()])];
        opts
    };
    let err = common::generate(&doc(&json!({}), &json!({"schemas": {"Account": schema}})), &[], &with("Acount"))
        .expect_err("must fail");
    assert!(err.iter().any(|d| d.message.contains("`Acount`")), "{:#?}", err.0);
    common::generate(&doc(&json!({}), &json!({"schemas": {"Account": schema}})), &[], &with("Account"))
        .expect("a type's name");
    common::generate(&doc(&json!({}), &json!({"schemas": {"Account": schema}})), &[], &with("*")).expect("every type");
}

/// A key of `derives` that names an alias or a checked type warns: neither declares a type that takes the derive.
#[test]
fn a_derives_key_that_names_an_alias_or_a_checked_type_warns() {
    let schemas = json!({"Tag": {"type": "string"}, "Sku": {"type": "string", "pattern": "^[A-Z]{3}$"}});
    for key in ["Tag", "Sku"] {
        let mut opts = Options::default();
        opts.rust.derives = vec![(key.to_owned(), vec!["std::cmp::Ord".to_owned()])];
        let made = common::generate(&doc(&json!({}), &json!({"schemas": schemas})), &[], &opts).expect("generates");
        let warned =
            made.diagnostics.iter().any(|d| d.message.contains(&format!("`{key}`, an alias or a checked type")));
        assert!(warned, "{key}: {:#?}", made.diagnostics);
    }
}

/// An unquoted YAML `007` under `type: string` is the number 7: the type falls back to a JSON value and refuses
/// `"007"`. `generate` fails and points at the value.
#[test]
fn an_enum_value_outside_the_type_fails_generation() {
    let yaml = "openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths: {}\ncomponents:\n  schemas:\n    Code:\n      type: string\n      enum: [007, 1.10]\n";
    let spec = std::path::Path::new(common::Memory::DIR).join("openapi.yaml");
    let err =
        crate::generate::generate_from(&[spec], &Options::default(), &|_| Ok(yaml.to_owned())).expect_err("must fail");
    assert!(err.iter().any(|d| d.pointer.as_str() == "/components/schemas/Code/enum"), "{:#?}", err.0);
}

/// A scheme that the generator would read as another fails generation: an API key `in` another place than `header`,
/// `query` or `cookie` meant the header, and a missing `scheme` or `flows` meant a bearer token.
#[test]
fn a_security_scheme_that_is_read_as_another_fails_generation() {
    let schemes = [
        json!({"type": "apiKey", "name": "K", "in": "body"}),
        json!({"type": "apiKey", "name": "K"}),
        json!({"type": "http"}),
        json!({"type": "oauth2"}),
    ];
    for (i, scheme) in schemes.into_iter().enumerate() {
        let components = json!({"securitySchemes": {"local": scheme}});
        let d = doc(&secured_op(&json!([{"local": []}])), &components);
        let err = common::generate(&d, &[], &Options::default()).expect_err("must refuse");
        assert!(err.iter().any(|d| d.pointer.as_str() == "/components/securitySchemes/local"), "{i}: {:#?}", err.0);
        let client = client_only();
        common::generate(&d, &[], &client).expect_err("a client fails too");
    }
}

/// A link that sets a parameter its target does not have is valid OAS: the value is left out with a warning at the key.
/// `name` and `in.name` both name a parameter.
#[test]
#[expect(clippy::literal_string_with_formatting_args, reason = "a path template of the description")]
fn a_link_parameter_that_the_target_lacks_is_left_out_with_a_warning() {
    let id = json!({"in": "path", "name": "id", "required": true, "schema": {"type": "string"}});
    let link = |key: &str| json!({"next": {"operationId": "get_item", "parameters": {key: "$response.body#/id"}}});
    let paths = |key: &str| {
        json!({"/start": {"get": {"operationId": "start",
            "responses": {"200": {"description": "ok", "links": link(key)}}}},
            "/items/{id}": {"get": {"operationId": "get_item", "parameters": [id],
            "responses": {"204": {"description": "ok"}}}}})
    };
    for (key, fine) in [("id", true), ("path.id", true), ("idd", false)] {
        let (_, messages) = common::build(&doc(&paths(key), &json!({})), &[]);
        let warned = messages.iter().any(|m| {
            m.contains("/links/next/parameters/idd: ") && m.ends_with("it is left out. Remove it or fix its name")
        });
        assert_eq!(warned, !fine, "{key}: {messages:?}");
        common::generate(&doc(&paths(key), &json!({})), &[], &Options::default()).expect(key);
    }
}

/// The warning reads a link key as the generated code does: `path.id` refers to the path parameter `id`, not to a query
/// parameter whose name is `path.id`, so the value is left out with a warning.
#[test]
fn a_link_key_with_a_location_refers_only_to_that_location() {
    let doc = doc(
        &json!({"/start": {"get": {"operationId": "start", "responses": {"200": {"description": "ok",
            "links": {"next": {"operationId": "find", "parameters": {"path.id": "$response.body#/id"}}}}}}},
            "/items": {"get": {"operationId": "find",
            "parameters": [{"in": "query", "name": "path.id", "schema": {"type": "string"}}],
            "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let (_, messages) = common::build(&doc, &[]);
    assert!(messages.iter().any(|m| m.contains("/links/next/parameters/path.id: ")), "{messages:?}");
}

/// A header name ignores ASCII case (RFC 9110 section 5.1): the link key `header.x-request-id` refers to the header
/// parameter `X-Request-Id`.
#[test]
fn a_link_key_refers_to_a_header_in_any_case() {
    let doc = doc(
        &json!({"/start": {"get": {"operationId": "start", "responses": {"200": {"description": "ok",
            "links": {"next": {"operationId": "find", "parameters": {"header.x-request-id": "$response.body#/id"}}}}}}},
            "/items": {"get": {"operationId": "find",
            "parameters": [{"in": "header", "name": "X-Request-Id", "schema": {"type": "string"}}],
            "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let (_, messages) = common::build(&doc, &[]);
    assert!(!messages.iter().any(|m| m.contains("/links/next/parameters/")), "{messages:?}");
}

/// An operation's header parameter overrides the path's one whose name differs only in case: both are one parameter.
#[test]
fn an_operation_header_overrides_the_path_header_in_any_case() {
    let header = |name: &str| json!({"in": "header", "name": name, "schema": {"type": "string"}});
    let doc = doc(
        &json!({"/items": {"parameters": [header("X-Tenant")], "get": {"operationId": "find",
            "parameters": [header("x-tenant")], "responses": {"204": {"description": "ok"}}}}}),
        &json!({}),
    );
    let (api, _) = common::build(&doc, &[]);
    let wires: Vec<&str> = api.http.operations[0].params.iter().map(|p| p.wire.as_str()).collect();
    assert_eq!(wires, ["x-tenant"]);
}

/// A `$ref` into a response of a 2.0 or 3.0 description resolves against the description as written: the upgrade
/// moves a 2.0 response `schema` under `content` and drops the siblings of a 3.0 `$ref`.
#[test]
fn a_reference_into_a_path_resolves_as_written() {
    let word = json!({"type": "object", "properties": {"text": {"type": "string"}}});
    let v20 = json!({"swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": {
        "/words/{id}": {"get": {"parameters": [{"name": "id", "in": "path", "required": true, "type": "string"}],
            "responses": {"200": {"description": "ok", "schema": {"type": "array", "items": word}}}}},
        "/lexemes": {"get": {"responses": {"200": {"description": "ok",
            "schema": {"$ref": "#/paths/~1words~1%7Bid%7D/get/responses/200/schema/items"}}}}}}});
    let monster = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let v30 = json!({"openapi": "3.0.3", "info": {"title": "t", "version": "1"}, "paths": {
        "/monsters": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema":
            {"$ref": "#/components/schemas/Monster", "allOf": {"0": {"properties": {"size": {"type": "string"}}}}}}}}}}},
        "/sizes": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema":
            {"$ref": "#/paths/~1monsters/get/responses/200/content/application~1json/schema/allOf/0/properties/size"}}}}}}}},
        "components": {"schemas": {"Monster": monster}}});
    for d in [v20, v30] {
        common::generate(&d, &[], &Options::default()).expect("resolves");
    }
}

/// A field whose object `default` Honig cannot check has none: that is a warning, not silence. An object that it checks
/// and a literal stay quiet.
#[test]
fn a_default_that_cannot_be_checked_is_a_warning() {
    let holder = json!({"type": "object", "properties": {
        "options": {"type": "object", "properties": {"on": {"type": "string", "format": "date"}}, "default": {"on": "2026-01-01"}},
        "frame": {"type": "object", "properties": {"color": {"type": "string"}}, "default": {"color": "white"}},
        "limit": {"type": "integer", "default": 10},
        "bias": {"type": ["object", "null"], "additionalProperties": {"type": "integer"}, "default": null}}});
    let made = common::generate(&doc(&json!({}), &json!({"schemas": {"Holder": holder}})), &[], &Options::default())
        .expect("generates");
    let warned: Vec<&str> = made.diagnostics.iter().map(|d| d.message.as_str()).collect();
    let at =
        |p: &str| made.diagnostics.iter().any(|d| d.pointer.as_str() == p && d.level == crate::diag::Level::Warning);
    assert!(at("/components/schemas/Holder/properties/options/default"), "{warned:?}");
    assert!(!at("/components/schemas/Holder/properties/frame/default"), "{warned:?}");
    assert!(!at("/components/schemas/Holder/properties/limit/default"), "{warned:?}");
    assert!(!at("/components/schemas/Holder/properties/bias/default"), "a `null` default changes nothing: {warned:?}");
    let options = "the `default` of `options` is not applied: Honig cannot check that it decodes as the type of the \
                   field: a missing value stays missing. Set it in your code or remove `default`";
    assert!(warned.contains(&options), "{warned:?}");
}

/// A keyword that no check runs is a warning, not silence: an upload is bytes. A `text/plain` body takes the type of its
/// schema, which checks it, so it needs none.
#[test]
fn a_limit_on_a_binary_body_is_a_warning_and_on_a_text_body_a_check() {
    let body = |media: &str, schema: Value| {
        json!({"/a": {"post": {"operationId": "a", "requestBody": {"content": {media: {"schema": schema}}},
            "responses": {"204": {"description": "ok"}}}}})
    };
    let text = body("text/plain", json!({"type": "string", "maxLength": 140}));
    let upload = body("application/octet-stream", json!({"type": "string", "format": "binary", "maxLength": 1000}));
    for (name, paths, warns) in [("text", text, false), ("upload", upload, true)] {
        let made = common::generate(&doc(&paths, &json!({})), &[], &Options::default()).expect("generates");
        let warned = made
            .diagnostics
            .iter()
            .any(|d| d.pointer.as_str().ends_with("/schema/maxLength") && d.message.contains("not checked"));
        assert_eq!(warned, warns, "{name}: {:#?}", made.diagnostics);
    }
}

/// A `text/plain` body with a string `format` takes the type that checks it. A schema of another type is not checked
/// against the text: a warning says so.
#[test]
fn a_text_body_is_checked_or_warned_about() {
    let body = |schema: Value| {
        json!({"/a": {"post": {"operationId": "a", "requestBody": {"content": {"text/plain": {"schema": schema}}},
            "responses": {"204": {"description": "ok"}}}}})
    };
    let uuid = doc(&body(json!({"type": "string", "format": "uuid"})), &json!({}));
    let files = common::generate(&uuid, &[], &Options::default()).unwrap().files;
    assert!(common::file(&files, "operations.rs").contains("UuidStr"), "the body is a checked uuid");
    let made =
        common::generate(&doc(&body(json!({"type": "integer", "minimum": 5})), &json!({})), &[], &Options::default())
            .expect("generates");
    let warned = made.diagnostics.iter().filter(|d| d.pointer.as_str().ends_with("/schema/type")).count();
    assert_eq!(warned, 1, "{:#?}", made.diagnostics);
}

/// A `2XX` response is a success as `200` is: its required header draws no warning of an error response, and the
/// server keeps the default `error_response`.
#[test]
fn a_2xx_response_is_a_success() {
    for status in ["200", "2XX"] {
        let paths = json!({"/a": {"get": {"operationId": "a", "responses": {status: {"description": "ok",
            "headers": {"X-Id": {"required": true, "schema": {"type": "string"}}}}}}}});
        let made = common::generate(&doc(&paths, &json!({})), &[], &Options::default()).expect("generates");
        assert!(
            made.diagnostics.iter().all(|d| !d.message.contains("error response")),
            "{status}: {:#?}",
            made.diagnostics
        );
        let server = common::file(
            &common::generate(&doc(&paths, &json!({})), &[], &Options::default()).unwrap().files,
            "server.rs",
        )
        .to_owned();
        assert!(server.contains("rejection.response()"), "{status}: the default `error_response`");
    }
}

/// A requirement on a scheme that the description never declares is one error, not two.
#[test]
fn an_undefined_scheme_is_reported_once() {
    let refused =
        common::generate(&doc(&secured_op(&json!([{"signedRequest": []}])), &json!({})), &[], &Options::default())
            .expect_err("an undefined scheme");
    let about: Vec<String> = refused.iter().map(ToString::to_string).filter(|m| m.contains("signedRequest")).collect();
    assert_eq!(about.len(), 1, "{about:#?}");
}

/// A scheme that refers to a schema, to itself or to nothing defines no check: a server would skip it.
#[test]
fn a_scheme_reference_to_no_scheme_fails_generation() {
    let refs = ["#/components/schemas/S", "#/components/securitySchemes/local", "#/components/securitySchemes/nope"];
    for r in refs {
        let components = json!({"schemas": {"S": {"type": "string"}}, "securitySchemes": {"local": {"$ref": r}}});
        common::generate(&doc(&secured_op(&json!([{"local": []}])), &components), &[], &Options::default())
            .expect_err(r);
    }
    let components = json!({"securitySchemes": {"local": {"$ref": "#/components/securitySchemes/real"},
        "real": {"type": "http", "scheme": "bearer"}}});
    let d = doc(&secured_op(&json!([{"local": []}])), &components);
    let consts = security_consts(&common::generate(&d, &[], &Options::default()).unwrap().files);
    assert_eq!(consts.len(), 1);
    assert!(!is_public(&consts[0]), "{}", consts[0]);
}

// `content` (3.2 Request Body / Response): "For requests that match multiple
// keys, only the most specific key is applicable."

/// Media types in the order the generated code checks them.
fn checked_media(code: &str, candidates: &[&str]) -> Vec<String> {
    let s = common::squash(code);
    let mut found: Vec<(usize, String)> = candidates
        .iter()
        .filter_map(|m| s.find(&format!("media_matches(req.content_type(),\"{m}\")")).map(|i| (i, (*m).to_owned())))
        .collect();
    found.sort();
    found.into_iter().map(|(_, m)| m).collect()
}

#[test]
fn most_specific_request_media_type_is_tried_first_in_any_order() {
    let keys = ["*/*", "text/*", "text/plain", "text/plain; charset=utf-8"];
    let orders = [[0, 1, 2, 3], [3, 2, 1, 0], [1, 0, 3, 2], [2, 0, 3, 1]];
    for order in orders {
        let content: serde_json::Map<String, Value> =
            order.iter().map(|&i| (keys[i].to_owned(), json!({"schema": {"type": "string"}}))).collect();
        let d = doc(
            &json!({"/u": {"post": {
                "operationId": "u",
                "requestBody": {"required": true, "content": content},
                "responses": {"204": {"description": "ok"}}
            }}}),
            &json!({}),
        );
        let seen = checked_media(&server_of(&d), &keys);
        let mut sorted = seen.clone();
        sorted.sort_by_key(|m| keys.iter().position(|k| k == m).map(std::cmp::Reverse));
        assert_eq!(seen, sorted, "document order {order:?}");
    }
}

// `pattern` (JSON Schema 2020-12 section 6.3.3): checked by Honig's `pattern` feature; one it cannot compile
// is an error, and generation refuses the document.

#[test]
fn a_pattern_that_does_not_compile_is_reported() {
    let (_, w) = common::build(
        &common::spec(
            "3.1.0",
            &json!({}),
            &json!({"schemas": {
                "Reversed": {"type": "string", "pattern": "[z-a]"},
                "Map": {"type": "object", "patternProperties": {"(unclosed": {"type": "string"}}},
                "Capitalized": {"type": "string", "pattern": "^\\p{Lu}[a-z]*$"}
            }}),
        ),
        &[],
    );
    assert!(w.iter().any(|m| m.starts_with("/components/schemas/Reversed/pattern:") && m.contains("[z-a]")), "{w:#?}");
    assert!(w.iter().any(|m| m.contains("/patternProperties/(unclosed:")), "{w:#?}");
    assert!(!w.iter().any(|m| m.contains("Capitalized")), "a Unicode property escape is valid ECMA-262: {w:#?}");
}

/// A type whose `pattern` does not compile would accept every value: generation refuses the document and points to it.
#[test]
fn a_pattern_that_does_not_compile_fails_generation() {
    let doc = |pattern: &str| {
        common::spec("3.1.0", &json!({}), &json!({"schemas": {"Code": {"type": "string", "pattern": pattern}}}))
    };
    let Err(d) = common::generate(&doc("[z-a]"), &[], &Options::default()) else {
        panic!("a pattern that does not compile must fail generation")
    };
    assert!(d.has_errors(), "{d:?}");
    assert!(
        d.iter().any(|e| e.pointer.as_str() == "/components/schemas/Code/pattern" && e.message.contains("[z-a]")),
        "{d:?}"
    );
    assert!(common::generate(&doc("^[A-Z]+$"), &[], &Options::default()).is_ok());
}

/// A pattern that only compiles without Unicode mode is checked that way only when both readings agree: a needless
/// escape of punctuation such as `\_` means the same in both. Any other part that Unicode mode refuses reads another
/// way without it, so generation stops at the pattern and names that part.
#[test]
fn a_pattern_that_reads_another_way_without_unicode_mode_fails_generation() {
    let refused = [
        (r"\p{Print}+", r"`\p{Print}` is no property of ECMA-262, and without it `\p` is the letter `p`"),
        ("[a-zA-Z0-9]{1-20}", "`{1-20}` is no quantifier, and without it `{1-20}` is literal text"),
        (r"\A(\d+)\z", r"`\A` is no escape of ECMA-262, and without it `\A` is the letter `A`"),
        (r"\x{60}", r"`\x` is no escape of ECMA-262, and without it `\x` is the letter `x`"),
    ];
    let accepted = [r"^[a-z\-]+$", r"^[\w\-\_\:]+$", r"a\-b\@c", r"\p{L}{2,}\x41\u{1F600}\cA"];
    let schemas: serde_json::Map<String, Value> = refused
        .iter()
        .map(|(p, _)| *p)
        .chain(accepted)
        .enumerate()
        .map(|(i, p)| (format!("Code{i}"), json!({"type": "string", "pattern": p})))
        .collect();
    let Err(d) =
        common::generate(&common::spec("3.1.0", &json!({}), &json!({"schemas": schemas})), &[], &Options::default())
    else {
        panic!("the refused patterns must fail")
    };
    let errors: Vec<String> = d.iter().map(|e| format!("{} {}", e.pointer, e.message)).collect();
    let expected: Vec<String> = refused
        .iter()
        .enumerate()
        .map(|(i, (p, why))| {
            format!("/components/schemas/Code{i}/pattern pattern `{p}` reads another way without Unicode mode, the only mode that compiles it: {why}")
        })
        .collect();
    assert_eq!(errors, expected);
}

/// 3.2 section 4.12.5 Style Values: "Combinations not represented in this table are
/// not permitted."
#[test]
fn a_style_outside_its_locations_is_an_error() {
    let param = |name: &str, at: &str, style: &str| json!({"name": name, "in": at, "style": style, "schema": {"type": "array", "items": {"type": "string"}}});
    let (_, w) = common::build(
        &doc(
            &json!({"/a/{p}": {"get": {
                "operationId": "a",
                "parameters": [
                    {"name": "p", "in": "path", "required": true, "style": "label", "schema": {"type": "string"}},
                    param("m", "query", "matrix"),
                    param("d", "header", "deepObject"),
                    param("f", "query", "form"),
                    param("c", "cookie", "cookie")
                ],
                "responses": {"204": {"description": "ok"}}
            }}}),
            &json!({}),
        ),
        &[],
    );
    let refused: Vec<&String> = w.iter().filter(|m| m.contains("is not allowed for `in:")).collect();
    assert_eq!(refused.len(), 2, "{w:#?}");
    assert!(
        refused
            .iter()
            .any(|m| m.contains("/parameters/1/style:") && m.contains("\"matrix\"") && m.contains("in: query"))
    );
    assert!(refused.iter().any(|m| m.contains("/parameters/2/style:") && m.contains("\"deepObject\"")));
}

// Parameter and Header Object `content` (3.2): "the media type ... and the
// schema" describe the value whatever the media type.

#[test]
fn a_text_plain_response_header_keeps_its_schema() {
    let (api, _) = common::build(
        &doc(
            &json!({"/a": {"get": {"operationId": "a", "responses": {"200": {
                "description": "ok",
                "headers": {
                    "X-Count": {"required": true, "content": {"text/plain": {"schema": {"type": "integer"}}}},
                    "X-Meta": {"content": {"application/json": {"schema": {"type": "object", "properties": {"n": {"type": "integer"}}}}}}
                }
            }}}}}),
            &json!({}),
        ),
        &[],
    );
    let headers = &api.http.operations[0].responses[0].headers;
    let count = headers.iter().find(|h| h.wire == "X-Count").expect("X-Count");
    assert_eq!(count.ty, Ty::Leaf(Leaf::Int(Int::I64)), "not untyped JSON");
    assert_eq!(count.codec, HeaderCodec::Simple { explode: false }, "text/plain carries the value's own text");
    assert_eq!(headers.iter().find(|h| h.wire == "X-Meta").expect("X-Meta").codec, HeaderCodec::Json);
}

/// 3.2 `components.mediaTypes`: a `content` entry may be a `$ref`.
#[test]
fn a_content_entry_may_reference_a_reusable_media_type() {
    let (api, w) = common::build(
        &doc(
            &json!({"/a": {"get": {
                "operationId": "a",
                "parameters": [{"name": "f", "in": "query", "content": {"application/json": {"$ref": "#/components/mediaTypes/Filter"}}}],
                "responses": {"200": {
                    "description": "ok",
                    "headers": {"X-N": {"required": true, "content": {"text/plain": {"$ref": "#/components/mediaTypes/Count"}}}}
                }}
            }}}),
            &json!({"mediaTypes": {
                "Filter": {"schema": {"type": "string", "maxLength": 4}},
                "Count": {"schema": {"type": "integer"}}
            }}),
        ),
        &[],
    );
    assert!(w.iter().all(|m| !m.contains("does not resolve")), "{w:#?}");
    let p = &api.http.operations[0].params[0];
    let Ty::Option(named) = &p.ty else { panic!("optional: {:?}", p.ty) };
    let Ty::Named(id) = named.as_ref() else { panic!("a checked type: {named:?}") };
    let crate::ir::types::Kind::Checked(c) = &api.types.get(*id).kind else { panic!("checked") };
    assert_eq!((&c.base, c.constraints.max_length), (&Ty::Leaf(Leaf::String), Some(4)));
    assert_eq!(api.http.operations[0].responses[0].headers[0].ty, Ty::Leaf(Leaf::Int(Int::I64)));
}

#[test]
fn a_content_parameter_is_validated_by_its_media_type_schema() {
    let (api, _) = common::build(
        &doc(
            &json!({"/a": {"get": {
                "operationId": "a",
                "parameters": [{"name": "filter", "in": "query", "content": {"application/json": {"schema": {"type": "string", "maxLength": 8}}}}],
                "responses": {"204": {"description": "ok"}}
            }}}),
            &json!({}),
        ),
        &[],
    );
    assert_eq!(api.http.operations[0].params[0].constraints.max_length, Some(8));
}

// JSON Schema drafts the generator claims to support (06, 07, 2019-09).

fn types_of(schemas: &Value) -> (String, Vec<String>) {
    let d = common::spec("3.1.0", &json!({}), &json!({"schemas": schemas}));
    let g = common::generate(&d, &[], &Options::default()).expect("generates");
    let warnings = g.diagnostics.iter().map(|d| format!("{}: {}", d.pointer, d.message)).collect();
    (common::squash(common::file(&g.files, "types.rs")), warnings)
}

#[test]
fn draft_07_tuple_with_additional_items_false_is_a_closed_tuple() {
    let (types, _) = types_of(&json!({"T": {
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "array",
        "items": [{"type": "string"}, {"type": "integer"}],
        "additionalItems": false,
        "minItems": 2
    }}));
    assert!(types.contains("pubtypeT=(String,i64);"), "{types}");
}

#[test]
fn draft_2019_09_recursive_ref_is_recursive() {
    let (types, warnings) = types_of(&json!({"Tree": {
        "$schema": "https://json-schema.org/draft/2019-09/schema",
        "$recursiveAnchor": true,
        "type": "object",
        "properties": {"kids": {"type": "array", "items": {"$recursiveRef": "#"}}}
    }}));
    assert!(types.contains("pubkids:Option<Vec<Self>>"), "{types}");
    assert!(warnings.is_empty(), "{warnings:#?}");
}

/// 2019-09 section 8.2.4.2: the outermost `$recursiveAnchor` of the dynamic scope
/// wins. So the recursion of an extension stays in the extension.
#[test]
fn draft_2019_09_recursive_ref_follows_the_extending_schema() {
    let (types, warnings) = types_of(&json!({
        "Tree": {
            "$schema": "https://json-schema.org/draft/2019-09/schema",
            "$recursiveAnchor": true,
            "type": "object",
            "properties": {"kids": {"type": "array", "items": {"$recursiveRef": "#"}}}
        },
        "LabeledTree": {
            "$recursiveAnchor": true,
            "$ref": "#/components/schemas/Tree",
            "properties": {"label": {"type": "string"}},
            "required": ["label"]
        },
        "Forest": {"type": "array", "items": {"$ref": "#/components/schemas/Tree"}}
    }));
    assert!(warnings.is_empty(), "{warnings:#?}");
    let body = |name: &str| {
        types.split(&format!("pubstruct{name}{{")).nth(1).and_then(|r| r.split_once('}')).map(|(b, _)| b.to_owned())
    };
    let tree = body("Tree").expect("Tree");
    assert!(tree.contains("pubkids:Option<Vec<Self>>"), "{tree}");
    let labeled = body("LabeledTree").expect("LabeledTree");
    assert!(labeled.contains("pubkids:Option<Vec<Self>>"), "an extension's children are extensions: {labeled}");
    assert!(labeled.contains("publabel:String"), "{labeled}");
    assert!(types.contains("pubtypeForest=Vec<Tree>;"), "no anchor outside: static: {types}");
}

/// Only a schema whose `$recursiveRef` lands on an anchor resolves dynamically: a `$ref` from an anchored schema to
/// any other stays a reference.
#[test]
fn draft_2019_09_a_static_target_stays_a_reference() {
    let (types, _) = types_of(&json!({
        "Tree": {
            "$schema": "https://json-schema.org/draft/2019-09/schema",
            "$recursiveAnchor": true,
            "type": "object",
            "properties": {"meta": {"$ref": "#/components/schemas/Meta"}, "node": {"$ref": "#/components/schemas/Node"}}
        },
        "Meta": {"type": "object", "properties": {"at": {"type": "string"}}},
        "Node": {"$id": "https://t.test/node", "type": "object", "properties": {"next": {"$recursiveRef": "#"}}}
    }));
    assert!(types.contains("pubmeta:Option<Meta>") && types.contains("pubnode:Option<Node>"), "{types}");
}

/// An extension that has an `allOf` of its own keeps it beside the copy of what it extends.
#[test]
fn draft_2019_09_recursive_extension_keeps_its_own_all_of() {
    let (types, _) = types_of(&json!({
        "Tree": {
            "$schema": "https://json-schema.org/draft/2019-09/schema",
            "$recursiveAnchor": true,
            "type": "object",
            "properties": {"kids": {"type": "array", "items": {"$recursiveRef": "#"}}}
        },
        "LabeledTree": {
            "$recursiveAnchor": true,
            "$ref": "#/components/schemas/Tree",
            "allOf": [{"properties": {"color": {"type": "string"}}}],
            "properties": {"label": {"type": "string"}}
        }
    }));
    let labeled = types.split("pubstructLabeledTree{").nth(1).and_then(|r| r.split_once('}')).map(|(b, _)| b);
    let labeled = labeled.unwrap_or_else(|| panic!("{types}"));
    assert!(labeled.contains("pubcolor:Option<String>") && labeled.contains("pubkids:Option<Vec<Self>>"), "{labeled}");
}

#[test]
fn draft_04_boolean_exclusive_bounds_still_bound_in_v31() {
    let mut diags = crate::diag::Diagnostics::default();
    let up = crate::upgrade::to_v32(
        common::spec(
            "3.1.0",
            &json!({}),
            &json!({"schemas": {"N": {"type": "integer", "minimum": 1, "exclusiveMinimum": true}}}),
        ),
        &mut diags,
    )
    .expect("upgrades");
    assert_eq!(up["components"]["schemas"]["N"], json!({"type": "integer", "exclusiveMinimum": 1}));
}

// Runtime expressions (3.2 "Runtime Expressions"): every form of the ABNF.

/// The grammar of the spec: `$url`, `$method`, `$statusCode` and `$request.` /
/// `$response.` with `header.`, `query.`, `path.` or `body`.
const EXPRESSIONS: &[&str] = &[
    "$url",
    "$method",
    "$statusCode",
    "$request.header.X-Trace",
    "$request.query.q",
    "$request.path.id",
    "$request.body",
    "$request.body#/user/uuid",
    "$response.header.Location",
    "$response.body",
    "$response.body#/id",
];

fn linked(params: &Value) -> Value {
    doc(
        &json!({
            "/things/{id}": {
                "post": {
                    "operationId": "make",
                    "parameters": [
                        {"name": "id", "in": "path", "required": true, "schema": {"type": "string"}},
                        {"name": "q", "in": "query", "schema": {"type": "string"}},
                        {"name": "X-Trace", "in": "header", "schema": {"type": "string"}}
                    ],
                    "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
                    "responses": {"201": {"description": "made", "links": {"Next": {"operationId": "take", "parameters": params}}}}
                }
            },
            "/take": {"get": {
                "operationId": "take",
                "parameters": [{"name": "v", "in": "query", "schema": {"type": "string"}}],
                "responses": {"204": {"description": "ok"}}
            }}
        }),
        &json!({}),
    )
}

#[test]
fn every_runtime_expression_form_reaches_a_value_source() {
    for e in EXPRESSIONS {
        let ops = common::squash(&operations_of(&linked(&json!({"v": e}))));
        let init = ops.split("take::Params{v:").nth(1).and_then(|r| r.split_once("}}}")).map_or("", |(head, _)| head);
        assert!(!init.is_empty() && !init.starts_with("None"), "{e} is never evaluated: {ops}");
        let static_source = e.starts_with("$request.path.")
            || e.starts_with("$request.query.")
            || e.starts_with("$request.header.")
            || e.starts_with("$response.body");
        if !static_source {
            assert!(init.contains(&format!("exchange.eval(\"{e}\")")), "{e}: {init}");
            assert!(ops.contains("exchange:&::honig::Exchange<'_>"), "{e} needs the exchange");
        }
    }
}

#[test]
fn a_declared_response_header_reaches_a_link_decoded() {
    let d = doc(
        &json!({"/pages": {"get": {
            "operationId": "page",
            "parameters": [{"name": "cursor", "in": "query", "schema": {"type": "string"}}],
            "responses": {"200": {
                "description": "a page",
                "headers": {
                    "Cursor": {"schema": {"type": "string"}},
                    "Size": {"required": true, "schema": {"type": "integer"}}
                },
                "links": {"Next": {"operationId": "range", "parameters": {"cursor": "$response.header.cursor", "from": "$response.header.Size"}}}
            }}
        }}, "/range": {"get": {
            "operationId": "range",
            "parameters": [
                {"name": "cursor", "in": "query", "required": true, "schema": {"type": "string"}},
                {"name": "from", "in": "query", "schema": {"type": "integer"}},
                {"name": "size", "in": "query", "required": true, "schema": {"type": "integer"}}
            ],
            "responses": {"204": {"description": "ok"}}
        }}}),
        &json!({}),
    );
    let ops = common::squash(&operations_of(&d));
    assert!(ops.contains("pubfnnext(cursor2:Option<String>,size2:i64,size:i64)->Option<"), "{ops}");
    assert!(ops.contains("cursor:cursor2?,from:Some(size2),size}"), "{ops}");
    assert!(!ops.contains("exchange"), "{ops}");
}

#[test]
fn embedded_expressions_in_a_template_are_each_evaluated() {
    let ops = common::squash(&operations_of(&linked(&json!({"v": "/x/{$request.path.id}?s={$statusCode}"}))));
    assert!(ops.contains(r#"template(&["/x/","?s=",""],vec!["#), "{ops}");
    assert!(ops.contains(r#"exchange.eval("$statusCode")"#), "{ops}");
}

#[test]
fn callback_url_expression_is_evaluated() {
    let d = doc(
        &json!({"/subscribe": {"post": {
            "operationId": "subscribe",
            "parameters": [{"name": "tenant", "in": "query", "schema": {"type": "string"}}],
            "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
            "responses": {"201": {"description": "ok"}},
            "callbacks": {"onEvent": {"{$request.body#/callbackUrl}/t/{$request.query.tenant}": {"post": {
                "operationId": "onEvent",
                "responses": {"204": {"description": "ok"}}
            }}}}
        }}}),
        &json!({}),
    );
    let ops = common::squash(&operations_of(&d));
    assert!(ops.contains("pubmodcallbacks{"), "{ops}");
    assert!(
        ops.contains("pubfnon_event_url(request:&super::Params,exchange:&::honig::Exchange<'_>)->Option<String>"),
        "{ops}"
    );
    assert!(ops.contains(r#"exchange.eval("$request.body#/callbackUrl")"#), "{ops}");
    assert!(ops.contains("request.tenant"), "{ops}");
}

#[test]
fn template_splitting_keeps_other_braces_literal() {
    // Through a link: the literal parts appear verbatim.
    let ops = common::squash(&operations_of(&linked(&json!({"v": "{a}{$method}{"}))));
    assert!(ops.contains(r#"template(&["{a}","{"],vec![exchange.eval("$method")])"#), "{ops}");
}

// Security Requirement Object (3.1+): "For other security scheme types, the
// array MAY contain a list of role names which are required for the
// execution". Several requirements are alternatives (OR).

fn fine_grained() -> Value {
    doc(
        &json!({"/issues": {
            "get": {
                "operationId": "listIssues",
                "security": [{"pat": ["issues:read"]}, {"pat": ["issues:write"]}],
                "responses": {"204": {"description": "ok"}}
            },
            "post": {
                "operationId": "createIssue",
                "security": [{"oauth": ["repo"]}],
                "responses": {"204": {"description": "ok"}}
            }
        }}),
        &json!({"securitySchemes": {
            "pat": {"type": "http", "scheme": "bearer"},
            "oauth": {"type": "oauth2", "flows": {"clientCredentials": {
                "tokenUrl": "https://example.com/token",
                "scopes": {"repo": "Full control of repositories", "read:org": "Read org membership"}
            }}}
        }}),
    )
}

/// Returns the variants of the enum `name` in the squashed server.
fn variants_of<'a>(server: &'a str, name: &str) -> Vec<&'a str> {
    let Some((decl, _)) = server.split(&format!("pubenum{name}{{")).nth(1).and_then(|r| r.split_once('}')) else {
        panic!("no {name}");
    };
    decl.split(',').filter(|v| !v.is_empty()).map(|v| v.rsplit("*/").next().unwrap_or(v)).collect()
}

/// Each scheme has its own scope enum: a token of one scheme cannot grant a scope of another.
#[test]
fn every_scope_and_role_is_a_variant_of_its_schemes_enum() {
    let server = common::squash(&server_of(&fine_grained()));
    let ops = common::squash(&operations_of(&fine_grained()));
    let pat = variants_of(&ops, "PatScope");
    let oauth = variants_of(&ops, "OauthScope");
    assert!(pat.iter().any(|v| v.ends_with("IssuesRead")) && pat.iter().any(|v| v.ends_with("IssuesWrite")), "{pat:?}");
    assert!(!pat.iter().any(|v| v.ends_with("Repo")), "no scope of `oauth` in `PatScope`: {pat:?}");
    assert!(oauth.iter().any(|v| v.ends_with("Repo")) && oauth.iter().any(|v| v.ends_with("ReadOrg")), "{oauth:?}");
    assert!(!oauth.iter().any(|v| v.ends_with("IssuesRead")), "{oauth:?}");
    assert!(ops.contains("///Fullcontrolofrepositories"), "OAuth2 descriptions become docs");
    for (name, v) in [("issues:read", "IssuesRead"), ("issues:write", "IssuesWrite"), ("read:org", "ReadOrg")] {
        assert!(ops.contains(&format!("Self::{v}=>\"{name}\"")), "{v} as_str");
        assert!(ops.contains(&format!("\"{name}\"=>Some(Self::{v})")), "{v} from_name");
    }
    assert!(!ops.contains("pubenumScope{"), "no enum that merges the schemes");
    assert!(server.contains("Option<::honig::Granted<Self::Pat,PatScope>>"), "verify_pat grants `PatScope`");
    assert!(server.contains("Option<::honig::Granted<Self::Oauth,OauthScope>>"), "verify_oauth grants `OauthScope`");
}

#[test]
fn or_of_roles_on_one_scheme_keeps_both_alternatives() {
    let consts = security_consts(&common::generate(&fine_grained(), &[], &Options::default()).unwrap().files);
    assert!(
        consts.contains(
            &r#"&[&[(Scheme::Bearer("pat"),&["issues:read"])],&[(Scheme::Bearer("pat"),&["issues:write"])]]"#
                .to_owned()
        ),
        "{consts:#?}"
    );
}

#[test]
fn no_scopes_means_no_scope_enum() {
    let server = common::squash(&server_of(&doc(&secured_op(&json!([{"local": []}])), &bearer())));
    assert!(!server.contains("pubenumLocalScope"), "an empty enum would be uninhabited noise");
    assert!(server.contains("Option<Self::Local>"), "a scheme without scopes returns its value alone");
}

/// The server's own refusals go out as one documented problem. An error body that requires a member the problem lacks
/// (a `const` of its own), declares its own `errors`, or is closed under a status that sends `errors` does not accept
/// it: the generated `Api` requires `error_response`, which maps each refusal to that body.
#[test]
fn an_error_body_that_refuses_the_default_problem_requires_error_response() {
    let server = |schema: Value| {
        let d = doc(
            &json!({"/orders": {"post": {
                "operationId": "createOrder",
                "responses": {
                    "201": {"description": "Created"},
                    "4XX": {"description": "Refused", "content": {"application/problem+json": {"schema": schema}}}
                }
            }}}),
            &json!({}),
        );
        common::squash(&server_of(&d))
    };
    let required = "fnerror_response(rejection:&RejectedRequest)->super::types::";
    let rfc = json!({"title": {"type": "string"}, "status": {"type": "integer"}, "detail": {"type": "string"}, "type": {"type": "string"}});
    for schema in [
        json!({"type": "object", "required": ["detail", "object"],
            "properties": {"detail": {"type": "string"}, "object": {"type": "string", "const": "error"}}}),
        json!({"type": "object", "properties": {"errors": {"type": "array", "items": {"type": "object", "additionalProperties": false,
            "properties": {"field": {"type": "string"}}}}}}),
        json!({"type": "object", "additionalProperties": false, "properties": rfc}),
    ] {
        assert!(server(schema.clone()).contains(required), "{schema}");
    }
}

/// An error body whose fields no standard names (a token endpoint's `{error, error_description}` with a required enum)
/// makes the generated `Api` require `error_response`, which maps it. `generate` reports nothing.
#[test]
fn an_unfillable_error_body_requires_error_response() {
    let d = doc(
        &json!({"/token": {"post": {
            "operationId": "token",
            "responses": {
                "200": {"description": "Tokens"},
                "400": {"description": "Refused", "content": {"application/json": {"schema": {
                    "type": "object",
                    "required": ["error", "error_description"],
                    "properties": {
                        "error": {"type": "string", "enum": ["invalid_grant", "invalid_request"]},
                        "error_description": {"type": "string"}
                    }
                }}}}
            }
        }}}),
        &json!({}),
    );
    let generated = common::generate(&d, &[], &Options::default()).expect("generates");
    assert!(generated.diagnostics.is_empty(), "{:?}", generated.diagnostics);
    let server = common::squash(common::file(&generated.files, "server.rs"));
    assert!(server.contains("fnerror_response(rejection:&RejectedRequest)->super::types::"), "{server}");
}

/// `allOf: [$ref: Base, {type: object, properties: ...}]` merges into one struct that contains every member: its fields
/// are checked as typed. Two members that both declare `name` merge too, and the
/// body also decodes as each member: one struct would keep only one of their schemas.
#[test]
fn an_all_of_that_one_struct_cannot_hold_checks_each_member() {
    let body = json!({"/products": {"post": {
        "operationId": "createProduct",
        "requestBody": {"required": true, "content": {"application/json": {
            "schema": {"$ref": "#/components/schemas/Product"}}}},
        "responses": {"201": {"description": "Created"}}
    }}});
    let generated = |second: Value| {
        let schemas = json!({"schemas": {
            "Base": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string", "maxLength": 9}}},
            "Product": {"allOf": [{"$ref": "#/components/schemas/Base"}, second]}
        }});
        let files = common::generate(&doc(&body, &schemas), &[], &Options::default()).unwrap().files;
        [common::file(&files, "types.rs"), common::file(&files, "operations.rs")].concat()
    };
    let typed = generated(json!({"type": "object", "properties": {"sku": {"type": "string"}}}));
    let lossy = generated(json!({"type": "object", "properties": {"name": {"maxLength": 5}}}));
    assert!(!typed.contains(".decode_ref::<") && lossy.contains(".decode_ref::<"), "{typed}\n{lossy}");
}

/// An error body of RFC 9457 `problem+json` is filled by the RFC's member names: the generated `Api` gives
/// `error_response` a default, and no impl needs to write it.
#[test]
fn a_problem_json_error_body_needs_no_error_response() {
    let d = doc(
        &json!({"/orders": {"post": {
            "operationId": "createOrder",
            "responses": {
                "201": {"description": "Created"},
                "4XX": {"description": "Refused", "content": {"application/problem+json": {"schema": {
                    "type": "object",
                    "properties": {"title": {"type": "string"}, "status": {"type": "integer"}, "detail": {"type": "string"}}
                }}}}
            }
        }}}),
        &json!({}),
    );
    let server = common::squash(&server_of(&d));
    assert!(
        server.contains("fnerror_response(rejection:RejectedRequest)->::honig::Response{rejection.response()}"),
        "{server}"
    );
}

/// Two scheme names that differ only in case or separators map to one Rust item. Numbering them would follow the
/// document order, and a reorder would swap their validators: generation fails and names both.
#[test]
fn two_schemes_with_one_rust_name_are_an_error() {
    let key = |name: &str| json!({"type": "apiKey", "in": "header", "name": name});
    let (_, w) = common::build(
        &doc(&json!({}), &json!({"securitySchemes": {"api-key": key("X-A"), "api_key": key("X-B")}})),
        &[],
    );
    assert!(
        w.iter().any(|m| m.starts_with("/components/securitySchemes/api_key:")
            && m.contains("`api-key` and `api_key` map to the same item")),
        "{w:#?}"
    );
}

/// The client picks one of several operation servers by name. One with only a `url`, or with a `description` that
/// another shares, is named after its URL: a reorder keeps each name with its server. Names still equal are numbered
/// in the sorted order of their URLs, and the numbered one warns.
#[test]
fn an_operation_server_without_a_name_of_its_own_is_named_by_its_url() {
    let names = |servers: Value| {
        let paths = json!({"/a": {"get": {"operationId": "a", "servers": servers,
            "responses": {"204": {"description": "ok"}}}}});
        let (api, w) = common::build(&doc(&paths, &json!({})), &[]);
        let names: Vec<String> = api.http.operations[0].servers.iter().filter_map(|s| s.name.clone()).collect();
        (names, w)
    };
    let (one, two) = (json!({"url": "https://one.example"}), json!({"url": "https://two.example/v1"}));
    let (forward, w) = names(json!([one, two]));
    assert_eq!(forward, ["one_example", "two_example_v1"], "{w:#?}");
    let (back, _) = names(json!([two, one]));
    assert_eq!(back, ["two_example_v1", "one_example"]);
    let live = |url: &str| json!({"url": url, "description": "Live"});
    let (shared, w) = names(json!([live("https://eu.example"), live("https://us.example")]));
    assert_eq!(shared, ["eu_example", "us_example"], "{w:#?}");
    let (same, w) = names(json!([two, one, one]));
    assert_eq!(same, ["two_example_v1", "one_example", "one_example2"]);
    assert!(
        w.iter().any(|m| m.starts_with("/paths/~1a/get/servers/2:") && m.contains("it is `OneExample2`")),
        "{w:#?}"
    );
}

/// Each diagnostic points at the keyword that causes it, and says what is wrong.
#[test]
fn each_diagnostic_points_at_its_keyword() {
    let mut failed: Vec<&str> = vec![];
    let body = |media: Value| {
        json!({"/a": {"post": {"operationId": "a", "requestBody": {"content": {"application/jsonl": media}},
            "responses": {"204": {"description": "ok"}}}}})
    };
    // A problem of `itemSchema` is at `itemSchema`.
    let (_, w) =
        common::build(&doc(&body(json!({"itemSchema": {"$ref": "#/components/schemas/Nope"}})), &json!({})), &[]);
    failed.extend(
        (!(w.iter().any(|m| m.contains("/itemSchema/$ref:")) && w.iter().all(|m| !m.contains("/schema/$ref:"))))
            .then_some("itemSchema"),
    );
    // A boolean `exclusiveMinimum` in 3.1 is converted with a word.
    let exclusive = json!({"schemas": {"N": {"type": "integer", "minimum": 1, "exclusiveMinimum": true}}});
    let (_, w) = common::build(&common::spec("3.1.0", &json!({}), &exclusive), &[]);
    failed.extend(
        (!(w.iter().any(|m| m.starts_with("/components/schemas/N/exclusiveMinimum:")))).then_some("exclusiveMinimum"),
    );
    // A reference of a scheme that no build fetches says so, not that a feature is missing.
    let ftp = json!({"schemas": {"F": {"$ref": "ftp://example.com/f.yaml"}}});
    let (_, w) = common::build(&doc(&json!({}), &ftp), &[]);
    failed.extend(
        (!(w.iter().any(|m| m.contains("is not supported")) && w.iter().all(|m| !m.contains("remote-refs"))))
            .then_some("scheme"),
    );
    // A schema that refers back to itself outside `components/schemas` is unchecked, with a word.
    let x = "#/components/schemas/A/properties/x";
    let looped =
        json!({"schemas": {"A": {"type": "object", "properties": {"x": {"type": "array", "items": {"$ref": x}}}}}});
    let (_, w) = common::build(&doc(&json!({}), &looped), &[]);
    failed.extend((!(w.iter().any(|m| m.contains("refers back to itself")))).then_some("cycle"));
    // A schema without `type` accepts any other value through its `Other` variant, which shows it: no warning, in an
    // `if` either.
    let cond = json!({"schemas": {"C": {"oneOf": [{"type": "object"}, {"type": "string"}],
        "if": {"properties": {"a": {"const": 1}}, "minProperties": 0}, "then": {"required": ["b"]}},
        "Product": {"properties": {"sku": {"type": "string"}}}}});
    let (_, w) = common::build(&doc(&json!({}), &cond), &[]);
    failed.extend((!w.is_empty()).then_some("no type"));
    assert!(failed.is_empty(), "{failed:?}");
}

/// A schema under `dependentSchemas`, `unevaluatedProperties`, `unevaluatedItems` or `contentSchema` is validated as
/// any other: its reference that does not resolve is an error at its pointer.
#[test]
fn every_subschema_is_validated() {
    let nope = json!({"$ref": "#/components/schemas/Nope"});
    for key in ["dependentSchemas", "unevaluatedProperties", "unevaluatedItems", "contentSchema"] {
        let sub = if key == "dependentSchemas" { json!({"a": nope}) } else { nope.clone() };
        let schema = json!({"schemas": {"S": {"type": "object", key: sub}}});
        let (_, w) = common::build(&doc(&json!({}), &schema), &[]);
        let at = if key == "dependentSchemas" { format!("/{key}/a/$ref:") } else { format!("/{key}/$ref:") };
        assert!(w.iter().any(|m| m.starts_with("/components/schemas/S") && m.contains(&at)), "{key}: {w:#?}");
    }
}

/// An `Accept`, `Content-Type` or required `Authorization` header parameter is ignored (OAS 3.2 section 4.12.2): one
/// warning each says so, and generation goes on.
#[test]
fn an_ignored_header_parameter_is_a_warning() {
    let param = |name: &str| json!({"name": name, "in": "header", "required": true, "schema": {"type": "string"}});
    let params = [param("Accept"), param("Content-Type"), param("Authorization")];
    let paths = json!({"/a": {"get": {"operationId": "a", "parameters": params,
        "responses": {"204": {"description": "ok"}}}}});
    let made = common::generate(&doc(&paths, &json!({})), &[], &Options::default()).expect("generates");
    for i in ["0", "1", "2"] {
        let at = format!("/paths/~1a/get/parameters/{i}");
        let warned =
            made.diagnostics.iter().filter(|d| d.pointer.as_str() == at && d.message.contains("is ignored")).count();
        assert_eq!(warned, 1, "{at}: {:#?}", made.diagnostics);
    }
}

/// OAS 3.2 section 4.14.3.1: `itemSchema` describes each item of a sequential media type, so a body with one is a
/// sequence whatever its name. A JSON lines name under `x-` is read as JSON lines with no word; a name of no known
/// framing is read as JSON lines with a warning; a body of one value says that its `itemSchema` is not read.
#[test]
fn an_item_schema_makes_a_sequence() {
    for (media, lines, warned) in
        [("application/x-jsonl", true, false), ("application/vnd.shop.orders", true, true), ("text/csv", false, true)]
    {
        let paths = json!({"/orders": {"get": {"operationId": "export", "responses": {"200": {"description": "ok",
            "content": {media: {"itemSchema": {"type": "object"}}}}}}}});
        let made = common::generate(&doc(&paths, &json!({})), &[], &client_only()).expect("generates");
        let client = common::file(&made.files, "client.rs");
        assert_eq!(client.contains("Framing::JsonLines"), lines, "{media}: {client}");
        let at = format!("/paths/~1orders/get/responses/200/content/{}/itemSchema", media.replace('/', "~1"));
        let warnings = made.diagnostics.iter().filter(|d| d.pointer.as_str() == at).count();
        assert_eq!(warnings, usize::from(warned), "{media}: {:#?}", made.diagnostics);
    }
}

/// A `deepObject` array, at the top or inside an object, generates without a diagnostic: Honig sends the form that
/// servers of that style read.
#[test]
fn a_deep_object_array_is_no_warning() {
    let paths = json!({"/products": {"get": {"operationId": "listProducts", "parameters": [
        {"name": "expand", "in": "query", "style": "deepObject", "explode": true,
            "schema": {"type": "array", "items": {"type": "string"}}},
        {"name": "filter", "in": "query", "style": "deepObject", "explode": true, "schema": {"type": "object",
            "properties": {"skus": {"type": "array", "items": {"type": "string"}}}}}],
        "responses": {"204": {"description": "ok"}}}}});
    let made = common::generate(&doc(&paths, &json!({})), &[], &Options::default()).expect("generates");
    assert!(made.diagnostics.is_empty(), "{:#?}", made.diagnostics);
}

/// `x-enum-varnames` as a list names the values by position, so a reordered `enum` renames them: it warns. An object
/// from value to name does not.
#[test]
fn enum_names_by_position_warn() {
    let schemas =
        |names: Value| json!({"schemas": {"E": {"type": "integer", "enum": [1, 2], "x-enum-varnames": names}}});
    let warned = |names: Value| {
        let (_, w) = common::build(&doc(&json!({}), &schemas(names)), &[]);
        w.iter().any(|m| m.starts_with("/components/schemas/E/x-enum-varnames:"))
    };
    assert!(warned(json!(["One", "Two"])), "a list");
    assert!(!warned(json!({"1": "One", "2": "Two"})), "an object");
}

/// A schema that applies itself to the same value accepts no value where it meets itself again, with a warning
/// (JSON Schema 2020-12 section 9.4.1). Through `oneOf` or `not` that meaning does not hold: an error. Neither
/// generation nor the generated check runs without end.
#[test]
fn a_schema_that_applies_itself_ends() {
    let me = json!({"$ref": "#/components/schemas/T"});
    let int = json!({"type": "integer"});
    let made =
        |schemas: &Value| common::generate(&doc(&json!({}), &json!({"schemas": schemas})), &[], &Options::default());
    let integer = |schemas: Value| {
        let made = made(&schemas).unwrap_or_else(|d| panic!("{schemas}: {:?}", d.0));
        assert!(made.diagnostics.iter().any(|d| d.message.contains("9.4.1")), "{schemas}: a warning");
        let types = common::file(&made.files, "types.rs").to_owned();
        assert!(types.contains("pub type T = i64;"), "{schemas}: {types}");
    };
    integer(json!({"T": {"anyOf": [me, int]}}));
    integer(json!({"T": {"anyOf": [{"allOf": [me]}, int]}}));
    let refused = |schemas: Value, why: &str| {
        let Err(d) = made(&schemas) else { panic!("{schemas} generates") };
        assert!(d.0.iter().any(|d| d.message.contains(why)), "{schemas}: {:?}", d.0);
    };
    let u = json!({"$ref": "#/components/schemas/U"});
    refused(json!({"T": {"oneOf": [me, int]}}), "through `oneOf`");
    refused(json!({"T": {"oneOf": [{"allOf": [me]}, int]}}), "through `oneOf`");
    refused(json!({"T": {"oneOf": [u, int]}, "U": {"oneOf": [me, {"type": "string"}]}}), "through `oneOf`");
    refused(json!({"T": {"type": "integer", "not": me}}), "through `not`");
    refused(json!({"T": {"allOf": [me]}}), "accepts no value");
    refused(json!({"T": u, "U": me}), "accepts no value");
    refused(json!({"T": {"if": me, "then": int}}), "through `if`");
    let warned = |schemas: Value| {
        let made = made(&schemas).unwrap_or_else(|d| panic!("{schemas}: {:?}", d.0));
        assert!(made.diagnostics.iter().any(|d| d.message.contains("9.4.1")), "{schemas}: a warning");
    };
    warned(json!({"T": {"if": {"type": "string"}, "then": me, "else": int}}));
    warned(json!({"T": {"type": "object", "dependentSchemas": {"sku": me}}}));
}

/// Two schemas that apply each other each keep the other's meaning up to where they meet themselves again:
/// `T: anyOf [U, integer]` and `U: anyOf [T, string]` both accept a string or an integer, so they are one type.
#[test]
fn schemas_that_apply_each_other_keep_both_meanings() {
    let schemas = json!({
        "T": {"anyOf": [{"$ref": "#/components/schemas/U"}, {"type": "integer"}]},
        "U": {"anyOf": [{"$ref": "#/components/schemas/T"}, {"type": "string"}]},
    });
    let made = common::generate(&doc(&json!({}), &json!({"schemas": schemas})), &[], &Options::default())
        .unwrap_or_else(|d| panic!("{:?}", d.0));
    let types = common::file(&made.files, "types.rs").to_owned();
    assert!(types.contains("pub enum T {\n    Integer(i64),\n    String(String),\n}"), "{types}");
    assert!(types.contains("pub type U = T;"), "{types}");
}

/// A ring of schemas that are each a union of the next and an integer accepts an integer, in every member: one type,
/// however long the ring and however often a branch repeats.
#[test]
fn a_ring_of_unions_is_one_type() {
    let to = |i: usize| json!({"$ref": format!("#/components/schemas/S{i}")});
    let ring: serde_json::Map<String, Value> = (0..3)
        .map(|i| (format!("S{i}"), json!({"anyOf": [to((i + 1) % 3), {"type": "integer"}, {"type": "integer"}]})))
        .collect();
    let made = common::generate(&doc(&json!({}), &json!({"schemas": ring})), &[], &Options::default())
        .unwrap_or_else(|d| panic!("{:?}", d.0));
    let types = common::file(&made.files, "types.rs").to_owned();
    assert!(types.contains("pub type S0 = i64;"), "{types}");
    assert!(types.contains("pub type S1 = S0;") && types.contains("pub type S2 = S0;"), "{types}");
}

/// A ring of a dozen schemas that apply each other generates, and so does a dozen that are each a union of all
/// others. A dozen that each apply all others with a `minimum` beside would take the factorial of a dozen copies: an
/// error, at once.
#[test]
fn many_schemas_that_apply_each_other_end() {
    let to = |i: usize| json!({"$ref": format!("#/components/schemas/S{i}")});
    let made = |schemas: serde_json::Map<String, Value>| {
        common::generate(&doc(&json!({}), &json!({"schemas": schemas})), &[], &Options::default())
    };
    let ring = (0..12).map(|i| (format!("S{i}"), json!({"anyOf": [to((i + 1) % 12), {"type": "integer"}]})));
    made(ring.collect()).unwrap_or_else(|d| panic!("{:?}", d.0));
    let all_others =
        |i: usize| (0..12).filter(|j| *j != i).map(to).chain([json!({"type": "integer"})]).collect::<Vec<_>>();
    let unions = (0..12).map(|i| (format!("S{i}"), json!({"anyOf": all_others(i)})));
    made(unions.collect()).unwrap_or_else(|d| panic!("{:?}", d.0));
    let clique = (0..12).map(|i| (format!("S{i}"), json!({"anyOf": all_others(i), "minimum": 0})));
    let Err(d) = made(clique.collect()) else { panic!("a dozen schemas that apply each other generate") };
    assert!(d.0.iter().any(|d| d.message.contains("too many ways")), "{:?}", d.0);
}

/// A `$ref` inside a schema with an `$id` resolves against that `$id` (JSON Schema 2020-12 section 8.2.1):
/// `#/components/schemas/Product` there refers into the schema itself. Where it has no such place, the error names the
/// `$id` and says what to do.
#[test]
fn a_reference_that_an_id_sends_nowhere_names_the_id() {
    let page = json!({
        "$id": "https://example.com/schemas/ProductPage",
        "type": "object",
        "properties": {"items": {"type": "array", "items": {"$ref": "#/components/schemas/Product"}}},
    });
    let paths = json!({"/products": {"get": {"operationId": "list", "responses": {"200": {"description": "ok",
        "content": {"application/json": {"schema": page}}}}}}});
    let products = json!({"schemas": {"Product": {"type": "object", "properties": {"sku": {"type": "string"}}}}});
    let Err(d) = common::generate(&doc(&paths, &products), &[], &Options::default()) else {
        panic!("the reference resolves")
    };
    let message = d.0.iter().find(|d| d.pointer.as_str().ends_with("/items/items/$ref")).map(|d| d.message.as_str());
    let message = message.unwrap_or_else(|| panic!("{:?}", d.0));
    assert!(
        message.starts_with(
            "`#/components/schemas/Product` resolves against the `$id` `https://example.com/schemas/ProductPage`"
        ),
        "{message}"
    );
    assert!(message.contains("remove the `$id`"), "{message}");
}

/// A `oneOf` whose every branch is the same schema as another, but for annotations, refuses every value: each value
/// matches two or none. Generation fails. A tag pinned in each branch, or a required property of one, tells them apart.
#[test]
fn a_one_of_of_the_same_schema_twice_fails() {
    let item = |title: &str, extra: Value| {
        let mut s = json!({"title": title, "type": "object", "required": ["kind"],
            "properties": {"kind": {"type": "string"}, "name": {"type": "string"}}});
        s["properties"].as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s
    };
    let made = |candle: Value, jar: Value| {
        let schemas = json!({"Candle": candle, "Jar": jar, "Item": {
            "oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
            "discriminator": {"propertyName": "kind"}}});
        common::generate(&doc(&json!({}), &json!({"schemas": schemas})), &[], &Options::default())
    };
    let Err(d) = made(item("Candle", json!({})), item("Jar", json!({}))) else {
        panic!("the same schema twice generates")
    };
    assert!(
        d.0.iter().any(|d| d.pointer.as_str() == "/components/schemas/Item/oneOf"
            && d.message.contains("each branch is the same schema as another")),
        "{:?}",
        d.0
    );
    let pinned = |tag: &str| json!({"kind": {"const": tag}});
    made(item("Candle", pinned("candle")), item("Jar", pinned("jar"))).unwrap_or_else(|d| panic!("{:?}", d.0));
    let mut candle = item("Candle", json!({"batch": {"type": "string"}}));
    candle["required"] = json!(["kind", "batch"]);
    made(candle, item("Jar", json!({}))).unwrap_or_else(|d| panic!("{:?}", d.0));
    // One pair of duplicates leaves the other branches: the `oneOf` still accepts an integer, with a warning.
    let flag = json!({"schemas": {"Flag": {"oneOf": [{"type": "boolean"}, {"type": "boolean"}, {"type": "integer"}]}}});
    let made =
        common::generate(&doc(&json!({}), &flag), &[], &Options::default()).unwrap_or_else(|d| panic!("{:?}", d.0));
    assert!(
        made.diagnostics.iter().any(|d| d.message.contains("#0 and #1 are the same schema")),
        "{:?}",
        made.diagnostics
    );
}

/// `enum: []` lists no value, so no value meets the schema: generation fails at the `enum`.
#[test]
fn an_empty_enum_fails() {
    let empty = json!({"schemas": {"Grade": {"enum": []}}});
    let Err(d) = common::generate(&doc(&json!({}), &empty), &[], &Options::default()) else {
        panic!("an empty enum generates")
    };
    assert!(d.0.iter().any(|d| d.pointer.as_str() == "/components/schemas/Grade/enum"), "{:?}", d.0);
}

/// A schema that accepts no value fails generation only where a value must meet it. Under `not` it turns into "any
/// value", as the schema of an optional property it forbids the property, and as one branch of a union it is a branch
/// that never matches: each generates.
#[test]
fn a_schema_that_accepts_no_value_fails_only_where_it_must_be_met() {
    let made = |schema: Value| {
        common::generate(&doc(&json!({}), &json!({"schemas": {"Item": schema}})), &[], &Options::default())
    };
    let never = json!({"type": "string", "minLength": 5, "maxLength": 2});
    let empty = json!({"enum": []});
    for free in [
        json!({"not": never}),
        json!({"not": empty}),
        json!({"type": "object", "properties": {"sku": empty}}),
        json!({"anyOf": [empty, {"type": "integer"}]}),
    ] {
        made(free.clone()).unwrap_or_else(|d| panic!("{free}: {:?}", d.0));
    }
    for must in [never, json!({"type": "object", "required": ["sku"], "properties": {"sku": empty}})] {
        assert!(made(must.clone()).is_err(), "{must} generates");
    }
}

/// `false` accepts no value: an `allOf` with it, or a union of nothing else, accepts none either and fails generation.
/// As the schema of a property `false` only forbids it, and under `not` it accepts every value.
#[test]
fn a_schema_that_false_empties_fails() {
    let made = |schema: Value| {
        common::generate(&doc(&json!({}), &json!({"schemas": {"Item": schema}})), &[], &Options::default())
    };
    for never in [json!({"allOf": [false]}), json!({"anyOf": [false]}), json!({"oneOf": [false]})] {
        assert!(made(never.clone()).is_err(), "{never} generates");
    }
    for free in [
        json!({"type": "object", "properties": {"sku": false}}),
        json!({"not": {"allOf": [false]}}),
        json!({"anyOf": [false, {"type": "integer"}]}),
    ] {
        made(free.clone()).unwrap_or_else(|d| panic!("{free}: {:?}", d.0));
    }
}

/// XML maps an object. Another XML body, such as a `oneOf`, stays raw text: a warning at its schema says so. A string
/// schema asks for the text itself and gets no warning, with `format: binary` too.
#[test]
fn an_xml_body_that_stays_raw_text_is_a_warning() {
    let object = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let either = json!({"oneOf": [object, {"type": "string"}]});
    let binary = json!({"type": "string", "format": "binary"});
    for (schema, warns) in [(either, true), (object, false), (json!({"type": "string"}), false), (binary, false)] {
        let paths = json!({"/a": {"get": {"operationId": "a", "responses": {"200": {"description": "ok",
            "content": {"application/xml": {"schema": schema}}}}}}});
        let made = common::generate(&doc(&paths, &json!({})), &[], &Options::default())
            .expect("a valid description generates");
        let at = "/paths/~1a/get/responses/200/content/application~1xml/schema";
        let warned = made.diagnostics.iter().any(|d| d.pointer.as_str() == at && d.message.contains("raw text"));
        assert_eq!(warned, warns, "{schema}: {:#?}", made.diagnostics);
    }
}

/// XML maps a list and a value too: inside one root element. A root without `xml.name` that is no component gets the
/// name of the response, with a warning. An object with no properties stays raw text, and the warning says why.
#[test]
fn an_xml_list_or_value_is_typed_and_a_root_without_a_name_is_a_warning() {
    let parcels = json!({"type": "array", "items": {"type": "string", "xml": {"name": "parcel"}}});
    let named = json!({"type": "array", "xml": {"name": "parcels"}, "items": {"type": "string"}});
    for (schema, warning) in [
        (parcels, Some("an XML list has no root name: Honig writes `<AOk>`. Set `xml.name` to choose it")),
        (json!({"type": "integer"}), Some("an XML value has no root name: Honig writes `<AOk>`")),
        (named, None),
        (json!({"type": "integer", "xml": {"name": "count"}}), None),
        (json!({"type": "object"}), Some("is an object with no properties: its schema names none of its elements")),
        (json!({"properties": {"id": {"type": "integer"}}}), Some("can be one of several types")),
    ] {
        let paths = json!({"/a": {"get": {"operationId": "a", "responses": {"200": {"description": "ok",
            "content": {"application/xml": {"schema": schema}}}}}}});
        let made = common::generate(&doc(&paths, &json!({})), &[], &Options::default())
            .expect("a valid description generates");
        let at = "/paths/~1a/get/responses/200/content/application~1xml/schema";
        let got: Vec<&str> =
            made.diagnostics.iter().filter(|d| d.pointer.as_str() == at).map(|d| d.message.as_str()).collect();
        match warning {
            Some(w) => assert!(got.iter().any(|m| m.contains(w)), "{schema}: {got:#?}"),
            None => assert!(got.is_empty(), "{schema}: {got:#?}"),
        }
    }
}

/// A link with both `operationId` and `operationRef` fails generation, in `components.links` as in a response.
#[test]
fn a_component_link_with_an_operation_id_and_ref_fails_generation() {
    let both = json!({"operationId": "a", "operationRef": "#/paths/~1a/get"});
    let mut d =
        doc(&json!({"/a": {"get": {"operationId": "a", "responses": {"204": {"description": "ok"}}}}}), &json!({}));
    d["components"]["links"] = json!({"Both": both});
    let err = common::generate(&d, &[], &Options::default()).expect_err("must refuse");
    assert!(
        err.iter().any(|d| d.pointer.as_str() == "/components/links/Both" && d.message.contains("mutually exclusive")),
        "{:#?}",
        err.0
    );
}

/// Each component reached through a long chain of `$ref`s is the component at its end: a parameter, a header, a
/// request body, a response, a security scheme and the schema of a union branch. One walk follows every chain until it
/// repeats a pointer; a loop of its own with a hop limit dropped what lay behind 8, 16 or 32 references (#205, #998,
/// #1003).
#[test]
fn every_component_behind_a_long_chain_of_references_is_reached() {
    const HOPS: usize = 40;
    // `kind` as `<prefix>0` .. `<prefix>40`, each referring to the next, and `end` at the last.
    let chain = |kind: &str, prefix: &str, end: Value| {
        let mut links: serde_json::Map<String, Value> = (0..HOPS)
            .map(|i| (format!("{prefix}{i}"), json!({"$ref": format!("#/components/{kind}/{prefix}{}", i + 1)})))
            .collect();
        links.insert(format!("{prefix}{HOPS}"), end);
        Value::Object(links)
    };
    let to = |kind: &str, prefix: &str| json!({"$ref": format!("#/components/{kind}/{prefix}0")});
    let total = json!({"type": "integer"});
    let product = json!({"type": "object", "required": ["sku"], "properties": {"sku": {"type": "string"}}});
    let bundle = json!({"type": "object", "required": ["items"], "properties": {"items": {"type": "array"}}});
    let mut schemas = chain("schemas", "Product", product);
    if let (Some(all), Value::Object(bundles)) = (schemas.as_object_mut(), chain("schemas", "Bundle", bundle)) {
        all.extend(bundles);
    }
    let d = doc(
        &json!({"/products": {"post": {
            "operationId": "createProduct",
            "security": [{"Key0": []}],
            "parameters": [to("parameters", "Limit")],
            "requestBody": to("requestBodies", "Draft"),
            "responses": {"201": to("responses", "Created")}
        }}}),
        &json!({
            "parameters": chain("parameters", "Limit", json!({"name": "limit", "in": "query", "schema": total})),
            "headers": chain("headers", "Total", json!({"schema": total})),
            "requestBodies": chain("requestBodies", "Draft", json!({"content": {"application/json": {"schema": {
                "oneOf": [to("schemas", "Product"), to("schemas", "Bundle")]}}}})),
            "responses": chain("responses", "Created", json!({"description": "created",
                "headers": {"X-Total": to("headers", "Total")},
                "content": {"application/json": {"schema": to("schemas", "Product")}}})),
            "securitySchemes": chain("securitySchemes", "Key", json!({"type": "apiKey", "in": "header", "name": "X-Key"})),
            "schemas": schemas
        }),
    );
    let generated = common::generate(&d, &[], &Options::default()).unwrap();
    assert!(generated.diagnostics.is_empty(), "{:?}", generated.diagnostics);
    let ops = common::squash(common::file(&generated.files, "operations.rs"));
    let types = common::squash(common::file(&generated.files, "types.rs"));
    let reached = ["publimit:Option<i64>", "body:types::Product0,x_total:Option<i64>", "Scheme::ApiKey"];
    for reached in reached {
        assert!(ops.contains(reached), "{reached} in {ops}");
    }
    for reached in ["Product0(Product0)", "Bundle0(Bundle0)"] {
        assert!(types.contains(reached), "{reached} in {types}");
    }
}

#[test]
fn the_checks_of_a_description_follow_a_long_chain_of_references() {
    const HOPS: usize = 40;
    let chain = |prefix: &str, end: &Value, links: &mut serde_json::Map<String, Value>| {
        for i in 0..HOPS {
            links.insert(format!("{prefix}{i}"), json!({"$ref": format!("#/components/schemas/{prefix}{}", i + 1)}));
        }
        links.insert(format!("{prefix}{HOPS}"), end.clone());
    };
    let product = json!({"type": "object", "properties": {"sku": {"type": "string"}}});
    let mut schemas = serde_json::Map::new();
    chain("Product", &product, &mut schemas);
    chain("Copy", &product, &mut schemas);
    let line = json!({"oneOf": [
        {"$ref": "#/components/schemas/Product0"}, {"$ref": "#/components/schemas/Copy0"}, {"type": "string"}]});
    schemas.insert("Line".to_owned(), line);
    let d = common::spec(
        "3.1.0",
        &json!({"/products": {"get": {
            "operationId": "listProducts",
            "parameters": [{"name": "filter", "in": "cookie", "explode": false,
                "schema": {"$ref": "#/components/schemas/Product0"}}],
            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {
                "$ref": "#/components/schemas/Line"}}}}}
        }}}),
        &json!({"schemas": schemas}),
    );
    let warnings: Vec<String> =
        common::generate(&d, &[], &Options::default()).unwrap().diagnostics.iter().map(ToString::to_string).collect();
    for found in
        ["joins items with commas", "#/components/schemas/Product0 and #/components/schemas/Copy0 are the same"]
    {
        assert!(warnings.iter().any(|w| w.contains(found)), "{found} in {warnings:?}");
    }
}
