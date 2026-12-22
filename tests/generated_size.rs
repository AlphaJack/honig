//! How the size of the generated code grows with the description: each file in proportion to it. One more schema,
//! operation, field or parameter adds the same code whatever is there already. `benches/scaling.rs` checks what
//! generating costs.

#![expect(clippy::disallowed_methods, reason = "writes the description the generator loads")]

use std::collections::BTreeMap;

use cargo_honig::__private::{Options, phases};
use serde_json::{Map, Value, json};

#[path = "../benches/support/shapes.rs"]
mod shapes;

/// How many times larger the second description of a shape is than the first.
const STEP: usize = 4;
/// The largest `k` in `size ~ n^k` that a file may show.
const MAX_EXPONENT: f64 = 1.1;

/// Returns the lines and the bytes of each file generated from `description`, by name.
fn sizes(name: &str, description: &Value) -> BTreeMap<String, [usize; 2]> {
    let file = std::env::temp_dir().join(format!("generated-size-{name}-{}.json", std::process::id()));
    std::fs::write(&file, description.to_string()).unwrap();
    let opts = Options::default();
    let loaded = phases::load(std::slice::from_ref(&file), &opts).unwrap();
    std::fs::remove_file(&file).unwrap();
    let ir = phases::ir(&loaded, &opts);
    let trees = phases::emit(&ir, &opts);
    let generated = phases::print(&loaded, ir, trees, &opts).unwrap();
    generated.files.iter().map(|(name, code)| (name.clone(), [code.lines().count(), code.len()])).collect()
}

/// Checks that no file of `shape` grows faster than [`MAX_EXPONENT`] allows from `n` to [`STEP`] times `n`.
#[track_caller]
fn check(name: &str, shape: impl Fn(usize) -> Value, n: usize) {
    let (small, large) = (sizes(name, &shape(n)), sizes(name, &shape(n * STEP)));
    assert!(small.keys().eq(large.keys()), "{name}: {:?} and {:?}", small.keys(), large.keys());
    let to_f64 = bench_support::to_f64;
    for ((file, before), after) in small.iter().zip(large.values()) {
        for (unit, before, after) in [("lines", before[0], after[0]), ("bytes", before[1], after[1])] {
            let k = (to_f64(after as u64) / to_f64(before as u64)).log(to_f64(STEP as u64));
            println!("{name} {file}: {before} to {after} {unit}, n^{k:.2}");
            assert!(
                k <= MAX_EXPONENT,
                "{name} {file}: {before} to {after} {unit} is n^{k:.2}, more than n^{MAX_EXPONENT}"
            );
        }
    }
}

/// More schemas and operations, in each way that a schema refers to another one.
#[test]
fn each_file_grows_with_the_description() {
    const BYTES: usize = 16 << 10;
    check("ref", shapes::reference, BYTES);
    check("any_of", shapes::any_of, BYTES);
    check("one_of", shapes::one_of, BYTES);
    check("all_of", shapes::all_of, BYTES);
    check("any_of_ring", shapes::ring, BYTES);
    check("unevaluated", shapes::unevaluated, BYTES);
    check("aliases", shapes::aliases, BYTES);
    check("default_responses", shapes::default_responses, BYTES);
}

/// A description of one operation, `op`, and `schemas`.
fn operation(op: &Value, schemas: &Value) -> Value {
    json!({"openapi": "3.2.0", "info": {"title": "Shop", "version": "1"}, "paths": {"/order": {"get": op}},
        "components": {"schemas": schemas}})
}

/// A description of an operation that returns the schema `Order` of `schemas`.
fn returned(schemas: &Value) -> Value {
    let content = json!({"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}});
    operation(
        &json!({"operationId": "getOrder", "responses": {"200": {"description": "The order",
        "content": content}}}),
        schemas,
    )
}

/// An object of `count` fields, all required or none.
fn fields(count: usize, required: bool) -> Value {
    let names: Vec<String> = (0..count).map(|i| format!("field{i}")).collect();
    let properties: Map<String, Value> =
        names.iter().map(|name| (name.clone(), json!({"type": "string", "maxLength": 80}))).collect();
    let required = if required { names } else { vec![] };
    returned(&json!({"Order": {"type": "object", "required": required, "properties": properties}}))
}

/// An operation of `count` query parameters, all required or none.
fn parameters(count: usize, required: bool) -> Value {
    let parameters: Vec<Value> = (0..count)
        .map(|i| json!({"name": format!("filter{i}"), "in": "query", "required": required, "schema": {"type": "string"}}))
        .collect();
    let ok = json!({"200": {"description": "The order"}});
    operation(&json!({"operationId": "getOrder", "parameters": parameters, "responses": ok}), &json!({}))
}

/// An enum of `count` values.
fn values(count: usize) -> Value {
    let values: Vec<String> = (0..count).map(|i| format!("value-{i}")).collect();
    returned(&json!({"Order": {"type": "string", "enum": values}}))
}

/// A union of `count` objects, each told from the others by a field that it requires.
fn branches(count: usize) -> Value {
    let mut schemas: Map<String, Value> = (0..count)
        .map(|i| {
            let (name, field) = (format!("Branch{i}"), format!("field{i}"));
            (name, json!({"type": "object", "required": [field], "properties": {field: {"type": "integer"}}}))
        })
        .collect();
    let refs: Vec<Value> = schemas.keys().map(|name| json!({"$ref": format!("#/components/schemas/{name}")})).collect();
    schemas.insert("Order".to_owned(), json!({"oneOf": refs}));
    returned(&Value::Object(schemas))
}

/// An operation of `count` responses.
fn responses(count: usize) -> Value {
    let responses: Map<String, Value> =
        (200..).take(count).map(|status: u16| (status.to_string(), json!({"description": "The order"}))).collect();
    operation(&json!({"operationId": "getOrder", "responses": responses}), &json!({}))
}

/// More entries in one schema or operation.
#[test]
fn each_file_grows_with_the_entries_of_one_item() {
    const ENTRIES: usize = 40;
    check("optional_fields", |n| fields(n, false), ENTRIES);
    check("required_fields", |n| fields(n, true), ENTRIES);
    check("optional_parameters", |n| parameters(n, false), ENTRIES);
    check("required_parameters", |n| parameters(n, true), ENTRIES);
    check("enum_values", values, ENTRIES);
    check("branches", branches, ENTRIES);
    check("responses", responses, ENTRIES);
}
