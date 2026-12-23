//! The `validate` command checks a document under its own version with
//! pointers into it. It never reports what an upgrade would translate.

use super::common;

use serde_json::{Value, json};

fn check(doc: &Value) -> Vec<String> {
    let (memory, path) = common::Memory::new(doc, &[]);
    let d = crate::load::validate_path(&path, &|p| memory.read(p));
    d.iter().map(|x| format!("{:?} {}: {}", x.level, x.pointer, x.message)).collect()
}

#[test]
fn newer_fields_are_errors_at_their_own_pointer() {
    let mut doc = common::spec(
        "3.1.0",
        &json!({"/x": {"query": {"responses": {"200": {"description": "ok"}}}},
            "/y": {"get": {"parameters": [{"name": "q", "in": "querystring", "content": {}}], "responses": {"200": {
                "description": "ok", "content": {"application/json": {"itemSchema": {}, "examples": {"one": {"dataValue": 1}}}}}}}}}),
        &json!({"examples": {"e": {"dataValue": 1}},
            "schemas": {"U": {"oneOf": [{}], "discriminator": {"propertyName": "k", "defaultMapping": "U"}},
                "Sku": {"type": "string", "xml": {"nodeType": "attribute"}}}}),
    );
    doc["tags"] = json!([{"name": "a", "parent": "b"}]);
    doc["servers"] = json!([{"url": "https://shop.example.com", "name": "shop"}]);
    let out = check(&doc);
    let at: Vec<&str> = out.iter().filter(|m| m.contains("OpenAPI 3.2")).filter_map(|m| m.split(':').next()).collect();
    assert_eq!(
        at,
        [
            "Error /tags/0/parent",
            "Error /servers/0/name",
            "Error /paths/~1x/query",
            "Error /paths/~1y/get/responses/200/content/application~1json/itemSchema",
            "Error /paths/~1y/get/responses/200/content/application~1json/examples/one/dataValue",
            "Error /components/examples/e/dataValue",
            "Error /components/schemas/U/discriminator/defaultMapping",
            "Error /components/schemas/Sku/xml/nodeType",
            "Error /paths/~1y/get/parameters/0/in"
        ],
        "{out:#?}"
    );
    assert!(out.iter().filter(|m| m.contains("OpenAPI 3.2")).all(|m| m.ends_with("this document is 3.1")), "{out:#?}");
}

/// A field newer than the document is an error inside a callback too.
#[test]
fn a_newer_field_inside_a_callback_is_an_error() {
    let summary = json!({"200": {"summary": "Seen", "description": "ok"}});
    let callback = json!({"{$request.body#/url}": {"post": {"responses": summary}}});
    let doc = common::spec(
        "3.1.0",
        &json!({"/x": {"post": {"responses": {"204": {"description": "ok"}}, "callbacks": {"seen": callback}}}}),
        &json!({"callbacks": {"shared": callback}}),
    );
    let out = check(&doc);
    let at: Vec<&str> = out.iter().filter(|m| m.contains("OpenAPI 3.2")).filter_map(|m| m.split(':').next()).collect();
    assert_eq!(
        at,
        [
            "Error /paths/~1x/post/callbacks/seen/{$request.body#~1url}/post/responses/200/summary",
            "Error /components/callbacks/shared/{$request.body#~1url}/post/responses/200/summary"
        ],
        "{out:#?}"
    );
}

/// A local `$ref` that leads nowhere and a security scheme without a field that its type requires are errors.
#[test]
fn a_dangling_ref_and_an_incomplete_scheme_are_errors() {
    let doc = common::spec(
        "3.2.0",
        &json!({"/a": {"get": {"responses": {"200": {"$ref": "#/components/responses/Missing"}}}}}),
        &json!({"securitySchemes": {"key": {"type": "apiKey", "in": "header"}}}),
    );
    let out = check(&doc);
    assert!(out.iter().any(|m| m.contains("`#/components/responses/Missing` does not resolve")), "{out:#?}");
    assert!(out.iter().any(|m| m.contains("`name` is required for this security scheme type")), "{out:#?}");
    let doc = common::spec(
        "3.2.0",
        &json!({"/a/{id}": {"get": {"security": [{"nope": []}], "responses": {"200": {"description": "ok"}}}}}),
        &json!({}),
    );
    let out = check(&doc);
    assert!(out.iter().any(|m| m.contains("security scheme `nope` is not defined")), "{out:#?}");
    assert!(out.iter().any(|m| m.contains("path parameter `id` is not declared")), "{out:#?}");
}

/// 3.2 rules a validator states: component names, tag parents that loop, siblings of `$ref`, and one `querystring`
/// parameter, which an operation's own parameter of the same name and place overrides.
#[test]
fn component_names_tag_loops_ref_siblings_and_querystrings() {
    let qs = |name: &str| json!({"name": name, "in": "querystring", "content": {"application/x-www-form-urlencoded": {"schema": {"type": "object"}}}});
    let mut doc = common::spec(
        "3.2.0",
        &json!({"/a": {"parameters": [qs("s")], "get": {"parameters": [qs("s")],
            "responses": {"200": {"$ref": "#/components/responses/Ok", "foo": 1, "x-note": 1}}}}}),
        &json!({"schemas": {"two words": {"type": "string"}}, "responses": {"Ok": {"description": "ok"}}}),
    );
    doc["tags"] = json!([{"name": "a", "parent": "b"}, {"name": "b", "parent": "a"}]);
    let out = check(&doc);
    let has = |text: &str| out.iter().any(|m| m.contains(text));
    assert!(has("component names may only use"), "{out:#?}");
    assert!(has("tag `a` is its own ancestor"), "{out:#?}");
    assert!(has("`foo` next to `$ref` is ignored") && !has("`x-note` next to"), "{out:#?}");
    assert!(!has("at most one `querystring`"), "{out:#?}");
}

/// OAS 3.0 recommends that the default of a server variable is in its `enum`. OAS 3.1 requires it.
#[test]
fn a_server_default_outside_its_enum_is_an_error_from_3_1_on() {
    for (version, level) in [("3.0.3", "Warning"), ("3.1.0", "Error"), ("3.2.0", "Error")] {
        let mut doc = common::spec(version, &json!({}), &json!({}));
        doc["servers"] = json!([{"url": "https://{stage}.example.com",
            "variables": {"stage": {"default": "test", "enum": ["live", "beta"]}}}]);
        let out = check(&doc);
        let start = format!("{level} /servers/0/variables/stage/default: ");
        assert!(matches!(&out[..], [one] if one.starts_with(&start)), "{version}: {out:#?}");
    }
}

/// 2.0 rules: a `file` parameter needs a form media type, `allowEmptyValue` belongs to `query` and `formData`, and an
/// array may contain arrays.
#[test]
fn file_parameters_empty_values_and_nested_arrays_in_v20() {
    let file = json!({"name": "f", "in": "formData", "type": "file"});
    let op = |consumes: &str, params: Value| json!({"/a": {"post": {"consumes": [consumes], "parameters": params, "responses": {"200": {"description": "ok"}}}}});
    for media in ["multipart/form-data", "application/x-www-form-urlencoded"] {
        assert_eq!(check(&swagger(&op(media, json!([file])), &json!({}))), Vec::<String>::new(), "{media}");
    }
    let empty = |at: &str| json!({"name": "e", "in": at, "type": "string", "allowEmptyValue": true});
    let out = check(&swagger(&op("application/json", json!([empty("query"), empty("header")])), &json!({})));
    assert_eq!(out.len(), 1, "{out:#?}");
    assert!(out[0].contains("parameters/1/allowEmptyValue"), "{out:#?}");
    let nested = |inner: Value| {
        let p = json!({"name": "n", "in": "query", "type": "array", "items": {"type": "array", "items": inner}});
        check(&swagger(&op("application/json", json!([p])), &json!({})))
    };
    assert_eq!(nested(json!({"type": "string"})), Vec::<String>::new());
    assert!(nested(json!({"type": "date"})).iter().any(|m| m.contains("parameters/0/items/items")));
}

#[test]
fn version_features_are_not_upgrade_noise() {
    // `nullable` is valid 3.0: nothing to report.
    let doc = common::spec("3.0.3", &json!({}), &json!({"schemas": {"A": {"type": "string", "nullable": true}}}));
    let out = check(&doc);
    assert_eq!(out, Vec::<String>::new());
}

fn swagger(paths: &Value, extra: &Value) -> Value {
    let mut doc = json!({"swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": paths});
    for (k, v) in extra.as_object().into_iter().flatten() {
        doc[k] = v.clone();
    }
    doc
}

/// One `body` parameter is the most a 2.0 operation has: one is fine and two are an error. An `x-` extension of a
/// schema is kept by the upgrade.
#[test]
fn one_body_parameter_is_fine_in_v20() {
    let body = |n: &str| json!({"name": n, "in": "body", "schema": {"type": "string"}});
    let one = swagger(
        &json!({"/a": {"post": {"parameters": [body("a")], "responses": {"200": {"description": "ok"}}}}}),
        &json!({}),
    );
    assert_eq!(check(&one), Vec::<String>::new());
    let two = swagger(
        &json!({"/a": {"post": {"parameters": [body("a"), body("b")], "responses": {"200": {"description": "ok"}}}}}),
        &json!({}),
    );
    assert!(check(&two).iter().any(|m| m.contains("at most one `body` parameter")));
}

/// A valid 2.0 document using most of 2.0: nothing to report.
#[test]
fn a_valid_v20_document_is_clean() {
    let doc = swagger(
        &json!({"/products/{id}": {
            "parameters": [{"name": "id", "in": "path", "required": true, "type": "string"}],
            "get": {
                "operationId": "getProduct",
                "parameters": [
                    {"name": "tags", "in": "query", "type": "array", "items": {"type": "string"}, "collectionFormat": "multi"},
                    {"$ref": "#/parameters/Limit"}
                ],
                "security": [{"oauth": ["read"]}, {"key": []}],
                "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Product"},
                    "headers": {"X-Rate": {"type": "integer"}}}, "default": {"$ref": "#/responses/Error"}}
            },
            "post": {
                "consumes": ["multipart/form-data"],
                "parameters": [{"name": "file", "in": "formData", "type": "file"}],
                "responses": {"204": {"description": "ok"}}
            }
        }}),
        &json!({
            "host": "api.example.com:8443", "basePath": "/v1", "schemes": ["https"],
            "parameters": {"Limit": {"name": "limit", "in": "query", "type": "integer"}},
            "responses": {"Error": {"description": "error"}},
            "definitions": {"Product": {"type": "object", "discriminator": "kind", "required": ["kind"],
                "properties": {"kind": {"type": "string"}}}},
            "securityDefinitions": {
                "oauth": {"type": "oauth2", "flow": "accessCode", "authorizationUrl": "https://a", "tokenUrl": "https://t", "scopes": {"read": "r"}},
                "key": {"type": "apiKey", "name": "X-Key", "in": "header"}
            },
            "tags": [{"name": "products"}]
        }),
    );
    assert_eq!(check(&doc), Vec::<String>::new());
}

/// `validate` reports the errors that stop `generate` for a 2.0 document, each once and at its place in the document as
/// written.
#[test]
fn an_error_of_a_v20_document_after_its_upgrade_is_reported() {
    let parameter = json!({"name": "id", "in": "path", "required": true, "type": "string"});
    let doc = swagger(
        &json!({"/orders/{id}/copies/{id}": {"get": {"parameters": [parameter], "responses": {"200": {"description": "ok",
            "schema": {"type": "object", "properties": {"state": {"type": "string", "enum": [1]}}}}}}}}),
        &json!({}),
    );
    let at = "/paths/~1orders~1{id}~1copies~1{id}";
    let mut out = check(&doc);
    out.sort();
    let starts = [
        format!("Error {at}/get/responses/200/schema/properties/state/enum"),
        format!("Error {at}: path variable `id` appears twice"),
    ];
    assert!(out.len() == 2 && out.iter().zip(&starts).all(|(m, start)| m.starts_with(start)), "{out:#?}");
}

/// Each case breaks one Swagger 2.0 rule. It is reported as an error at its pointer.
fn assert_rules(cases: Vec<(&str, Value, &str)>) {
    for (name, doc, want) in cases {
        let out = check(&doc);
        assert!(out.iter().any(|m| m.starts_with("Error") && m.contains(want)), "{name}: want `{want}` in {out:#?}");
    }
}

/// The upgrade of a 3.1 description reports its errors only: `nullable` has no effect but is no problem of the
/// document. An error does not hide the error that stops the decoding elsewhere.
#[test]
fn only_errors_of_the_upgrade_and_every_decode_error_are_reported() {
    let nullable =
        common::spec("3.1.0", &json!({}), &json!({"schemas": {"Sku": {"type": "string", "nullable": true}}}));
    assert_eq!(check(&nullable), Vec::<String>::new());
    let null = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Sku": {"type": null}}}));
    assert!(
        check(&null).iter().any(|m| m.starts_with("Error") && m.contains("write the string")),
        "{:?}",
        check(&null)
    );
    let both = common::spec(
        "3.1.0",
        &json!({"/orders": {"get": {"parameters": [{"name": "q", "in": "querystring", "content": {}}], "responses": {"200": "ok"}}}}),
        &json!({}),
    );
    let out = check(&both);
    assert!(out.iter().any(|m| m.contains("/parameters/0/in")), "{out:#?}");
    assert!(out.iter().any(|m| m.contains("/responses/200") && !m.contains("/parameters")), "{out:#?}");
}

/// A diagnostic of the second of two descriptions has its place in that file.
#[test]
fn a_diagnostic_is_placed_in_its_own_file() {
    let order = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Order": {"type": "object"}}}));
    let stock = common::spec("3.1.0", &json!({}), &json!({"schemas": {"Sku": {"type": "string", "nullable": true}}}));
    let (memory, first) = common::Memory::new(&order, &[("stock.json", &stock)]);
    let second = first.with_file_name("stock.json");
    let loaded = crate::load::load_paths_with(&[first, second], &[], &|p| memory.read(p));
    let places: Vec<String> = loaded.diagnostics.iter().filter_map(|d| Some(d.place.as_ref()?.file.clone())).collect();
    assert!(!places.is_empty() && places.iter().all(|f| f.ends_with("stock.json")), "{places:?}");
}

/// An operation with these parameters and one response.
fn op(params: &Value) -> Value {
    json!({"parameters": params, "responses": {"200": {"description": "ok"}}})
}

/// A 3.2 document whose paths are `paths`.
fn v32(paths: &Value) -> Value {
    common::spec("3.2.0", paths, &json!({}))
}

#[test]
fn v32_document_rules_are_checked() {
    let get = |params: Value| v32(&json!({"/orders": {"get": op(&params)}}));
    let status = |code: &str| v32(&json!({"/orders": {"get": {"responses": {code: {"description": "x"}}}}}));
    let text = json!({"application/json": {"schema": {"type": "string"}}});
    let filter = json!({"name": "filter", "in": "querystring", "content": text});
    assert_rules(vec![
        (
            "query",
            json!({"openapi": "3.2.0", "info": {"title": "t", "version": "1"}, "paths": {},
            "servers": [{"url": "https://shop.example.com/api?region=eu"}]}),
            "must not have a query or a fragment",
        ),
        ("letters", status("abc"), "`abc` is not a status code"),
        ("range", status("2ab"), "`2ab` is not a status code"),
        (
            "querystring and query",
            v32(&json!({"/orders": {"parameters": [filter],
            "get": op(&json!([{"name": "filter", "in": "query", "schema": {"type": "string"}}]))}})),
            "`querystring` and `query` parameters cannot be combined",
        ),
        (
            "querystring schema",
            get(json!([{"name": "q", "in": "querystring", "schema": {"type": "string"}, "content": text}])),
            "`querystring` parameters must use `content`",
        ),
        (
            "both",
            get(json!([{"name": "q", "in": "query", "schema": {"type": "string"}, "content": text}])),
            "`schema` and `content` are mutually exclusive",
        ),
        ("neither", get(json!([{"name": "q", "in": "query"}])), "a parameter needs `schema` or `content`"),
        (
            "two media",
            get(json!([{"name": "q", "in": "query",
            "content": {"application/json": {"schema": {}}, "text/plain": {"schema": {}}}}])),
            "`content` must have exactly one entry",
        ),
        (
            "explode",
            get(json!([{"name": "q", "in": "query", "explode": true, "content": text}])),
            "cannot be used with `content`",
        ),
    ]);
}

/// More 2.0 rules: a host with a path, a missing title, responses of extensions alone and a type of no parameter.
#[test]
fn v20_host_info_responses_and_parameter_types_are_checked() {
    let date = op(&json!([{"name": "since", "in": "query", "type": "date"}]));
    assert_rules(vec![
        ("host path", swagger(&json!({}), &json!({"host": "shop.example.com/v1"})), "`host` must be the host only"),
        ("title", json!({"swagger": "2.0", "info": {"version": "1"}, "paths": {}}), "/info: `title` is required"),
        (
            "extensions",
            swagger(&json!({"/a": {"get": {"responses": {"x-note": 1}}}}), &json!({})),
            "`responses` needs at least one response",
        ),
        ("date", swagger(&json!({"/a": {"get": date}}), &json!({})), "`type` must be `string`"),
    ]);
    let basic = swagger(&json!({}), &json!({"securityDefinitions": {"login": {"type": "basic"}}}));
    assert_eq!(check(&basic), Vec::<String>::new());
}

#[test]
fn v20_document_rules_are_checked() {
    assert_rules(vec![
        ("info", json!({"swagger": "2.0", "paths": {}}), "`info` is required"),
        ("host", swagger(&json!({}), &json!({"host": "https://x.com/v1"})), "/host: `host` must be the host only"),
        ("basePath", swagger(&json!({}), &json!({"basePath": "v1"})), "/basePath: `basePath` must start with `/`"),
        ("schemes", swagger(&json!({}), &json!({"schemes": ["ftp"]})), "/schemes/0: scheme"),
        ("unknown", swagger(&json!({}), &json!({"servers": []})), "/servers: unknown field `servers`"),
        (
            "responses",
            swagger(&json!({"/a": {"get": {}}}), &json!({})),
            "/paths/~1a/get: `responses` needs at least one",
        ),
        (
            "description",
            swagger(&json!({"/a": {"get": {"responses": {"200": {}}}}}), &json!({})),
            "/paths/~1a/get/responses/200: `description` is required",
        ),
        (
            "status",
            swagger(&json!({"/a": {"get": {"responses": {"2XX": {"description": "x"}}}}}), &json!({})),
            "`2XX` is not a status code",
        ),
    ]);
}

#[test]
fn v20_parameter_rules_are_checked() {
    assert_rules(vec![
        (
            "path-required",
            swagger(
                &json!({"/a/{id}": {"get": op(&json!([{"name": "id", "in": "path", "type": "string"}]))}}),
                &json!({}),
            ),
            "/parameters/0/required: path parameters must have `required: true`",
        ),
        (
            "path-missing",
            swagger(&json!({"/a/{id}": {"get": op(&json!([]))}}), &json!({})),
            "path variable `id` has no `in: path` parameter",
        ),
        (
            "path-extra",
            swagger(
                &json!({"/a": {"get": op(&json!([{"name": "id", "in": "path", "required": true, "type": "string"}]))}}),
                &json!({}),
            ),
            "path parameter `id` does not appear in the path",
        ),
        (
            "in",
            swagger(&json!({"/a": {"get": op(&json!([{"name": "q", "in": "cookie", "type": "string"}]))}}), &json!({})),
            "/parameters/0/in: `in` must be",
        ),
        (
            "type",
            swagger(&json!({"/a": {"get": op(&json!([{"name": "q", "in": "query"}]))}}), &json!({})),
            "/parameters/0/type: `type` must be",
        ),
        (
            "items",
            swagger(
                &json!({"/a": {"get": op(&json!([{"name": "q", "in": "query", "type": "array", "items": {}}]))}}),
                &json!({}),
            ),
            "/parameters/0/items/type: `type` must be",
        ),
    ]);
}

#[test]
fn v20_file_and_body_parameter_rules_are_checked() {
    assert_rules(vec![
        (
            "file",
            swagger(&json!({"/a": {"post": op(&json!([{"name": "f", "in": "query", "type": "file"}]))}}), &json!({})),
            "`type: file` is only for `formData` parameters",
        ),
        (
            "file-consumes",
            swagger(
                &json!({"/a": {"post": op(&json!([{"name": "f", "in": "formData", "type": "file"}]))}}),
                &json!({}),
            ),
            "a `type: file` parameter needs `consumes`",
        ),
        (
            "multi",
            swagger(
                &json!({"/a": {"get": op(&json!([{"name": "h", "in": "header", "type": "array", "items": {"type": "string"}, "collectionFormat": "multi"}]))}}),
                &json!({}),
            ),
            "`multi` is only for `query` and `formData`",
        ),
        (
            "body-schema",
            swagger(&json!({"/a": {"post": op(&json!([{"name": "b", "in": "body"}]))}}), &json!({})),
            "a `body` parameter needs `schema`",
        ),
        (
            "two-bodies",
            swagger(
                &json!({"/a": {"post": op(&json!([{"name": "a", "in": "body", "schema": {}}, {"name": "b", "in": "body", "schema": {}}]))}}),
                &json!({}),
            ),
            "at most one `body` parameter",
        ),
        (
            "body-form",
            swagger(
                &json!({"/a": {"post": op(&json!([{"name": "a", "in": "body", "schema": {}}, {"name": "f", "in": "formData", "type": "string"}]))}}),
                &json!({}),
            ),
            "`body` and `formData` parameters cannot be combined",
        ),
        (
            "duplicate-param",
            swagger(
                &json!({"/a": {"get": op(&json!([{"name": "q", "in": "query", "type": "string"}, {"name": "q", "in": "query", "type": "string"}]))}}),
                &json!({}),
            ),
            "duplicate parameter",
        ),
    ]);
}

#[test]
fn v20_reference_and_security_rules_are_checked() {
    assert_rules(vec![
        (
            "operationId",
            swagger(
                &json!({"/a": {"get": {"operationId": "x", "responses": {"200": {"description": "ok"}}}}, "/b": {"get": {"operationId": "x", "responses": {"200": {"description": "ok"}}}}}),
                &json!({}),
            ),
            "operationId `x` is also used",
        ),
        (
            "ref",
            swagger(
                &json!({"/a": {"get": {"responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Nope"}}}}}}),
                &json!({}),
            ),
            "`#/definitions/Nope` does not resolve",
        ),
        (
            "scheme-undefined",
            swagger(&json!({}), &json!({"security": [{"nope": []}]})),
            "security scheme `nope` is not defined",
        ),
        (
            "scheme-scopes",
            swagger(&json!({}), &json!({"securityDefinitions": {"b": {"type": "basic"}}, "security": [{"b": ["x"]}]})),
            "`b` is not `oauth2`: its scope list must be empty",
        ),
        (
            "oauth-urls",
            swagger(
                &json!({}),
                &json!({"securityDefinitions": {"o": {"type": "oauth2", "flow": "accessCode", "scopes": {}}}}),
            ),
            "this flow needs `authorizationUrl`",
        ),
        (
            "apikey-in",
            swagger(
                &json!({}),
                &json!({"securityDefinitions": {"k": {"type": "apiKey", "name": "k", "in": "cookie"}}}),
            ),
            "needs `in`: `query` or `header`",
        ),
        ("tags", swagger(&json!({}), &json!({"tags": [{"name": "a"}, {"name": "a"}]})), "duplicate tag `a`"),
    ]);
}

/// A MUST that documents break widely. It is reported but not as an error.
#[test]
fn a_v20_discriminator_outside_required_is_a_warning() {
    let doc = swagger(
        &json!({}),
        &json!({"definitions": {"Product": {"type": "object", "discriminator": "kind", "properties": {"kind": {"type": "string"}}}}}),
    );
    let out = check(&doc);
    assert_eq!(out.len(), 1, "{out:#?}");
    assert!(out[0].starts_with("Warning /definitions/Product/discriminator:"), "{out:#?}");
}

/// A cookie list behind a long chain of `$ref`s is still a list: every link is followed until one repeats.
#[test]
fn a_cookie_list_behind_a_long_ref_chain_is_refused() {
    let mut schemas = serde_json::Map::new();
    for i in 0..10 {
        schemas.insert(format!("L{i}"), json!({"$ref": format!("#/components/schemas/L{}", i + 1)}));
    }
    schemas.insert("L10".into(), json!({"type": "array", "items": {"type": "integer"}}));
    let paths = json!({"/d": {"get": {
        "parameters": [{"name": "ids", "in": "cookie", "explode": false, "schema": {"$ref": "#/components/schemas/L0"}}],
        "responses": {"204": {"description": "ok"}}
    }}});
    let out = check(&common::spec("3.2.0", &paths, &json!({"schemas": schemas})));
    assert_eq!(out.len(), 1, "{out:#?}");
    assert!(out[0].contains("commas"), "{out:#?}");
}

/// 3.2.1: `explode: false` is invalid with `in: cookie` for arrays and objects
/// (their items join with commas). A 3.2 document is refused. An earlier one
/// whose text allowed it gets a warning. A scalar or an exploded list is fine.
#[test]
fn a_cookie_list_without_explode_is_refused_in_v32_and_warned_before() {
    let cookie = |schema: Value, explode: bool| {
        json!({"/d": {"get": {
            "parameters": [{"name": "ids", "in": "cookie", "explode": explode, "schema": schema}],
            "responses": {"204": {"description": "ok"}}
        }}})
    };
    let list = json!({"type": "array", "items": {"type": "integer"}});
    let components = json!({"schemas": {"Prefs": {"type": "object"}}});
    let at = "/paths/~1d/get/parameters/0/explode";
    for (version, level) in [("3.2.0", "Error"), ("3.2.1", "Error"), ("3.1.1", "Warning")] {
        let out = check(&common::spec(version, &cookie(list.clone(), false), &components));
        assert_eq!(out.len(), 1, "{version}: {out:#?}");
        assert!(out[0].starts_with(&format!("{level} {at}")) && out[0].contains("commas"), "{version}: {out:#?}");
    }
    let by_ref = common::spec("3.2.0", &cookie(json!({"$ref": "#/components/schemas/Prefs"}), false), &components);
    assert_eq!(check(&by_ref).len(), 1, "an object behind a `$ref`");
    for (name, schema, explode) in [("scalar", json!({"type": "string"}), false), ("exploded", list, true)] {
        let doc = common::spec("3.2.0", &cookie(schema, explode), &components);
        assert_eq!(check(&doc), Vec::<String>::new(), "{name}");
    }
}

/// A `type` that names no type is reported once, with the names that `type` accepts, in each version and place.
#[test]
fn an_unknown_type_is_one_message_that_names_the_types() {
    for version in ["3.0.3", "3.1.1", "3.2.0"] {
        let d = json!({"openapi": version, "info": {"title": "t", "version": "1"}, "paths": {},
            "components": {"schemas": {"Jar": {"type": "object", "properties": {"sealed": {"type": "bool"}}}}}});
        let loaded = crate::load::load_str(&d.to_string());
        let at: Vec<&str> = loaded.diagnostics.iter().map(|x| x.message.as_str()).collect();
        let unknown = "unknown type \"bool\": use one of null, boolean, object, array, number, integer, string";
        assert_eq!(at, [unknown], "{version}");
    }
}

#[test]
fn query_parameter_names_are_case_sensitive_and_header_names_are_not() {
    let doc = |a: &str, b: &str, at: &str| {
        let d = json!({"openapi": "3.2.0", "info": {"title": "t", "version": "1"}, "paths": {"/b": {"get": {
            "parameters": [{"name": a, "in": at, "schema": {"type": "string"}}, {"name": b, "in": at, "schema": {"type": "string"}}],
            "responses": {"200": {"description": "ok"}}}}}});
        crate::load::load_str(&d.to_string()).diagnostics.iter().any(|x| x.message.contains("duplicate parameter"))
    };
    // `marker` and `Marker` are two query parameters.
    assert!(!doc("marker", "Marker", "query"));
    assert!(doc("X-Trace", "x-trace", "header"));
}

/// A path with a character that a URL path cannot contain is an error at its pointer, in 2.0 and in 3.x. A template
/// name, a `pchar` and a percent-encoded octet are fine.
#[test]
fn a_path_character_outside_a_url_path_is_an_error() {
    let ok = json!({"get": {"responses": {"200": {"description": "ok"}}}});
    let paths = json!({
        "/rooms/{room id}/invite ": ok, "/events#name": ok, "/products?v=2": ok, "/a%2": ok,
        "/orders/{id}/items;color=red:a@b%2F": ok
    });
    for doc in [common::spec("3.1.0", &paths, &json!({})), swagger(&paths, &json!({}))] {
        let out = check(&doc);
        let at: Vec<&str> = out
            .iter()
            .filter(|m| m.contains("a URL path cannot contain"))
            .filter_map(|m| m.split(':').next())
            .collect();
        assert_eq!(
            at,
            [
                "Error /paths/~1rooms~1{room id}~1invite ",
                "Error /paths/~1events#name",
                "Error /paths/~1products?v=2",
                "Error /paths/~1a%252"
            ],
            "{out:#?}"
        );
    }
}

/// A key of `additionalOperations` is the method a request sends: one that is no HTTP token fails at its pointer, at
/// validation and at generation. A request with it could never be sent.
#[test]
fn an_additional_operation_key_must_be_an_http_method() {
    let op = json!({"responses": {"204": {"description": "Copied."}}});
    let doc = common::spec(
        "3.2.0",
        &json!({"/products": {"additionalOperations": {"COPY": op, "COPY ALL": op}}}),
        &json!({}),
    );
    let error = "/paths/~1products/additionalOperations/COPY ALL: `COPY ALL` is no HTTP method";
    let found = check(&doc);
    assert!(found.iter().any(|d| d.starts_with("Error") && d.contains(error)), "{found:?}");
    assert!(!found.iter().any(|d| d.contains("additionalOperations/COPY:")), "{found:?}");
    let (_, generated) = common::build(&doc, &[]);
    assert!(generated.iter().any(|d| d.starts_with(error)), "{generated:?}");
}
