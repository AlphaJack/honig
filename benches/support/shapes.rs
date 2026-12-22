//! The descriptions that `benches/scaling.rs` generates code from and `tests/generated_size.rs` measures the output of:
//! each function returns one of about `size` bytes.

use serde_json::{Map, Value, json};

/// About how many bytes of description one schema and its operation need.
const SCHEMA_BYTES: usize = 400;
/// The same for [`any_of_chain`].
const ANY_OF_SCHEMA_BYTES: usize = 460;

/// A description of `count` products, each a schema with a reference to the one before and an operation that returns
/// it.
fn ref_chain(count: usize) -> Value {
    let mut schemas = Map::new();
    let mut paths = Map::new();
    for i in 0..count {
        let mut properties = json!({"id": {"type": "integer", "format": "int64"}, "name": {"type": "string",
            "maxLength": 80}, "tags": {"type": "array", "items": {"type": "string"}}});
        if let Some(before) = i.checked_sub(1) {
            properties["related"] = json!({"$ref": format!("#/components/schemas/Product{before}")});
        }
        schemas.insert(format!("Product{i}"), json!({"type": "object", "required": ["id"], "properties": properties}));
        let ok = json!({"description": "The product", "content": {"application/json": {"schema":
            {"$ref": format!("#/components/schemas/Product{i}")}}}});
        let get = json!({"operationId": format!("getProduct{i}"), "responses": {"200": ok}});
        paths.insert(
            format!("/products{i}/{{id}}"),
            json!({"get": get, "parameters": [{"name": "id", "in": "path",
            "required": true, "schema": {"type": "integer"}}]}),
        );
    }
    json!({"openapi": "3.2.0", "info": {"title": "Shop", "version": "1"}, "paths": paths,
        "components": {"schemas": schemas}})
}

/// A description of `count` products, each a union of the two before it and an object that requires them, and an
/// operation that returns it. Two branches of one type: the union is checked whole at run time. So a schema is reached
/// by many paths, and a check reaches every schema before it.
fn any_of_chain(count: usize) -> Value {
    products(count, |i| {
        let refs: Vec<Value> = [i.checked_sub(1), i.checked_sub(2)]
            .into_iter()
            .flatten()
            .map(|j| json!({"$ref": format!("#/components/schemas/Product{j}")}))
            .collect();
        let mut properties = json!({"id": {"type": "integer"}, "name": {"type": "string", "maxLength": 80}});
        for (k, r) in refs.iter().enumerate() {
            properties[format!("r{k}")] = r.clone();
        }
        let required: Vec<String> = (0..refs.len()).map(|k| format!("r{k}")).collect();
        let own = json!({"type": "object", "required": required, "properties": properties});
        if refs.is_empty() {
            own
        } else {
            let branches: Vec<Value> = refs.into_iter().chain([own]).collect();
            json!({"anyOf": branches})
        }
    })
}

/// A description of `count` schemas, each made by `schema` from its index, and an operation that returns each.
fn products(count: usize, schema: impl Fn(usize) -> Value) -> Value {
    let mut schemas = Map::new();
    let mut paths = Map::new();
    for i in 0..count {
        schemas.insert(format!("Product{i}"), schema(i));
        let ok = json!({"description": "The product", "content": {"application/json": {"schema":
            {"$ref": format!("#/components/schemas/Product{i}")}}}});
        paths.insert(
            format!("/products{i}"),
            json!({"get": {"operationId": format!("getProduct{i}"), "responses": {"200": ok}}}),
        );
    }
    json!({"openapi": "3.2.0", "info": {"title": "Shop", "version": "1"}, "paths": paths,
        "components": {"schemas": schemas}})
}

/// The object of product `i`: a property that only it requires, so a union tells it from the others.
fn own(i: usize) -> Value {
    json!({"type": "object", "required": [format!("p{i}")], "properties": {
        format!("p{i}"): {"type": "string", "maxLength": 80}, "id": {"type": "integer"}}})
}

/// Products whose `oneOf` contains the product before and an object of their own: unions nested as deep as the
/// description is long. A union counts the branches that match, so a nested one is judged at every level.
fn one_of_chain(count: usize) -> Value {
    products(count, |i| match i.checked_sub(1) {
        Some(before) => json!({"oneOf": [{"$ref": format!("#/components/schemas/Product{before}")}, own(i)]}),
        None => own(i),
    })
}

/// How many `allOf` members a chain merges before it starts again: a struct contains the fields of every member, so an
/// endless chain would grow its output with the square of its length.
const ALL_OF_RUN: usize = 8;

/// Products that are the `allOf` of the product before and an object of their own, in runs of [`ALL_OF_RUN`]. Each
/// merges the properties of its members, some declared by both.
fn all_of_chain(count: usize) -> Value {
    products(count, |i| match i.checked_sub(1).filter(|_| i % ALL_OF_RUN != 0) {
        Some(before) => json!({"allOf": [{"$ref": format!("#/components/schemas/Product{before}")}, own(i)]}),
        None => own(i),
    })
}

/// How many `anyOf` levels an [`unevaluated_chain`] nests before it starts again: past that depth generated code cannot
/// check `unevaluatedProperties` and generation fails.
const UNEVALUATED_RUN: usize = 5;

/// Products whose `anyOf` contains the product before and an object of their own, with `unevaluatedProperties: false`,
/// in runs of [`UNEVALUATED_RUN`]: checked whole, with the properties that any matching branch evaluates.
fn unevaluated_chain(count: usize) -> Value {
    products(count, |i| match i.checked_sub(1).filter(|_| i % UNEVALUATED_RUN != 0) {
        Some(before) => json!({"anyOf": [{"$ref": format!("#/components/schemas/Product{before}")}, own(i)],
            "unevaluatedProperties": false}),
        None => own(i),
    })
}

/// The inline objects of each order of a [`alias_chain`], from the outside in.
const ALIAS_LEVELS: [&str; 3] = ["line", "product", "price"];

/// A description of `count` operations that each return the same inline order: a line, its product, its price and a
/// currency code, each an inline object. Every operation's types are aliases of the first one's, and finding them takes
/// one pass per level.
fn alias_chain(count: usize) -> Value {
    let mut order = json!({"type": "object", "properties": {"currency": {"type": "string", "maxLength": 3}}});
    for level in ALIAS_LEVELS.iter().rev() {
        order = json!({"type": "object", "properties": {"id": {"type": "integer"}, *level: order}});
    }
    let mut paths = Map::new();
    for i in 0..count {
        let ok = json!({"description": "The order", "content": {"application/json": {"schema": order}}});
        let get = json!({"operationId": format!("getOrder{i}"), "responses": {"200": ok}});
        paths.insert(format!("/orders{i}"), json!({"get": get}));
    }
    json!({"openapi": "3.2.0", "info": {"title": "Shop", "version": "1"}, "paths": paths})
}

/// About how many bytes of description one operation of [`alias_chain`] needs.
const ALIAS_BYTES: usize = 410;

/// Products whose `anyOf` contains the next product and an integer, the last the first: one ring as long as the
/// description. Each applies the next on the same value, so the meaning of each comes from the whole ring.
fn any_of_ring(count: usize) -> Value {
    products(count, |i| {
        let next = format!("#/components/schemas/Product{}", (i + 1) % count);
        json!({"anyOf": [{"$ref": next}, {"type": "integer"}]})
    })
}

/// About how many bytes of description one product of [`any_of_ring`] and its operation need.
const RING_PRODUCT_BYTES: usize = 275;

/// About how many bytes of description one product of [`products`] and its operation need.
const PRODUCT_BYTES: usize = 370;

/// About how many bytes a `default` response adds to an operation.
const DEFAULT_BYTES: usize = 45;

/// [`ref_chain`] of about `size` bytes.
pub(crate) fn reference(size: usize) -> Value {
    ref_chain(size.div_ceil(SCHEMA_BYTES))
}

/// [`any_of_chain`] of about `size` bytes.
pub(crate) fn any_of(size: usize) -> Value {
    any_of_chain(size.div_ceil(ANY_OF_SCHEMA_BYTES))
}

/// [`one_of_chain`] of about `size` bytes.
pub(crate) fn one_of(size: usize) -> Value {
    one_of_chain(size.div_ceil(PRODUCT_BYTES))
}

/// [`all_of_chain`] of about `size` bytes.
pub(crate) fn all_of(size: usize) -> Value {
    all_of_chain(size.div_ceil(PRODUCT_BYTES))
}

/// [`any_of_ring`] of about `size` bytes.
pub(crate) fn ring(size: usize) -> Value {
    any_of_ring(size.div_ceil(RING_PRODUCT_BYTES))
}

/// [`unevaluated_chain`] of about `size` bytes.
pub(crate) fn unevaluated(size: usize) -> Value {
    unevaluated_chain(size.div_ceil(PRODUCT_BYTES))
}

/// [`alias_chain`] of about `size` bytes.
pub(crate) fn aliases(size: usize) -> Value {
    alias_chain(size.div_ceil(ALIAS_BYTES))
}

/// [`ref_chain`] of about `size` bytes whose operations each have a `default` response too.
pub(crate) fn default_responses(size: usize) -> Value {
    let mut description = ref_chain(size.div_ceil(SCHEMA_BYTES + DEFAULT_BYTES));
    if let Some(paths) = description["paths"].as_object_mut() {
        for path in paths.values_mut() {
            path["get"]["responses"]["default"] = json!({"description": "Any other answer"});
        }
    }
    description
}
