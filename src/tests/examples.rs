//! Example Objects reach the generated `documented_examples_decode` test in
//! every form: `value`, `dataValue`, `serializedValue` and `externalValue`.

use super::common;
use crate::json::Pointer;

use serde_json::{Value, json};

/// A `POST /products` JSON body with these `examples`.
fn body_spec(examples: &Value) -> Value {
    common::spec(
        "3.2.0",
        &json!({"/products": {"post": {
            "operationId": "add",
            "requestBody": {"content": {"application/json": {
                "schema": {"type": "object", "properties": {"name": {"type": "string"}}},
                "examples": examples,
            }}},
            "responses": {"204": {"description": "ok"}},
        }}}),
        &json!({}),
    )
}

/// A `GET /products` with one pipe-delimited `tags` query parameter.
fn param_spec(examples: &Value) -> Value {
    common::spec(
        "3.2.0",
        &json!({"/products": {"get": {
            "parameters": [{
                "name": "tags", "in": "query", "style": "pipeDelimited", "explode": false,
                "schema": {"type": "array", "items": {"type": "string"}},
                "examples": examples,
            }],
            "responses": {"204": {"description": "ok"}},
        }}}),
        &json!({}),
    )
}

/// Examples of the request body and the diagnostics.
fn body_examples(examples: &Value, files: &[(&str, &Value)]) -> (Vec<(Pointer, Value)>, Vec<String>) {
    let (api, diags) = common::build(&body_spec(examples), files);
    let body = api.http.operations[0].body.as_ref().expect("body");
    (body.contents[0].examples.clone(), diags)
}

/// A 3.0 schema documents its value with `example`. The pointer of a failing example refers to it as written.
#[test]
fn a_3_0_example_keeps_its_pointer() {
    let components = json!({"schemas": {"Sku": {
        "type": "object",
        "example": {"code": "MUG-1"},
        "properties": {"code": {"type": "string", "example": "MUG-1"}},
    }}});
    let (api, diags) = common::build(&common::spec("3.0.3", &json!({}), &components), &[]);
    let sku = api.types.defs.iter().find(|d| d.name == crate::ir::names::Name::new("Sku")).expect("Sku");
    let at: Vec<&str> = sku.examples.iter().map(|(at, _)| at.as_str()).collect();
    assert_eq!(at, ["/components/schemas/Sku/example"], "{diags:#?}");
    let crate::ir::types::Kind::Struct(s) = &sku.kind else { panic!("{:?}", sku.kind) };
    let at: Vec<&str> = s.fields[0].examples.iter().map(|(at, _)| at.as_str()).collect();
    assert_eq!(at, ["/components/schemas/Sku/properties/code/example"]);
}

#[test]
fn external_value_is_read_relative_to_the_description() {
    let honey = json!({"name": "Honey"});
    let (ex, diags) = body_examples(&json!({"honey": {"externalValue": "honey.json"}}), &[("honey.json", &honey)]);
    assert_eq!(ex.len(), 1, "{diags:#?}");
    assert!(ex[0].0.as_str().ends_with("/examples/honey/externalValue"), "{ex:?}");
    assert_eq!(ex[0].1, honey);
}

#[test]
fn missing_external_value_is_a_warning() {
    let (ex, diags) = body_examples(&json!({"gone": {"externalValue": "gone.json"}}), &[]);
    assert_eq!(ex, vec![]);
    assert!(diags.iter().any(|d| d.contains("/examples/gone/externalValue") && d.contains("gone.json")), "{diags:#?}");
}

#[test]
fn serialized_value_of_a_json_body_is_parsed() {
    let mug = json!({"name": "Mug"});
    let (ex, diags) = body_examples(&json!({"mug": {"serializedValue": mug.to_string()}}), &[]);
    assert_eq!(ex.len(), 1, "{diags:#?}");
    assert_eq!(ex[0].1, mug);
}

#[test]
fn serialized_parameter_examples_keep_their_wire_form() {
    let examples = json!({
        "two": {"dataValue": ["a", "b"], "serializedValue": "tags=a|b"},
        "plain": {"value": ["c"]},
    });
    let (api, _) = common::build(&param_spec(&examples), &[]);
    let p = &api.http.operations[0].params[0];
    assert_eq!(p.serialized.len(), 1, "{:?}", p.serialized);
    let (at, value, wire) = &p.serialized[0];
    assert!(at.as_str().ends_with("/examples/two/serializedValue"), "{at}");
    assert_eq!(value, &json!(["a", "b"]));
    assert_eq!(wire, "tags=a|b");
}

/// The generated examples test compares every documented `serializedValue`.
#[test]
fn serialized_parameter_examples_are_checked_by_the_generated_test() {
    let examples = json!({"two": {"dataValue": ["a", "b"], "serializedValue": "tags=a,b"}});
    let opts = crate::emit::Options { tests: true, ..crate::emit::Options::default() };
    let files = common::generate(&param_spec(&examples), &[], &opts).unwrap().files;
    let tests = common::file(&files, "tests.rs");
    assert!(tests.contains("fn wire("), "no wire check emitted");
    assert!(tests.contains("\"tags=a,b\""), "documented form not checked");
}

/// Each example is a row of one table: its JSON text a raw string, its check on one line.
#[test]
fn body_examples_are_a_table_of_raw_strings() {
    let examples = json!({"mug": {"value": {"name": "mug"}}, "cup": {"value": {"name": "cup"}}});
    let opts = crate::emit::Options { tests: true, ..crate::emit::Options::default() };
    let files = common::generate(&body_spec(&examples), &[], &opts).unwrap().files;
    let tests = common::file(&files, "tests.rs");
    assert!(tests.contains(r##"r#"{"name":"mug"}"#,"##), "{tests}");
    assert_eq!(tests.matches("value::<types::AddBody>,").count(), 2, "{tests}");
    assert!(!tests.contains(r#"\""#), "{tests}");
}

/// The own example of an email, hostname or decimal property is decoded into the type of its field. Only a binary
/// property is left out: its example refers to a file.
#[test]
fn the_example_of_an_email_property_is_checked() {
    let spec = json!({
        "openapi": "3.2.0",
        "info": {"title": "t", "version": "1"},
        "paths": {},
        "components": {"schemas": {"Customer": {"type": "object", "properties": {
            "email": {"type": "string", "format": "email", "examples": ["not-an-email"]},
            "photo": {"type": "string", "contentEncoding": "base64", "examples": ["photo.png"]},
        }}}},
    });
    let opts = crate::emit::Options { tests: true, ..crate::emit::Options::default() };
    let files = common::generate(&spec, &[], &opts).unwrap().files;
    let tests = common::file(&files, "tests.rs");
    assert!(tests.contains("not-an-email"), "{tests}");
    assert!(!tests.contains("photo.png"), "{tests}");
}
