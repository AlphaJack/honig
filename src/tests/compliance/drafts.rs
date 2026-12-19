//! JSON Schema drafts the generator claims to support (06, 07, 2019-09).

use serde_json::{Value, json};

use crate::emit::Options;
use crate::tests::common;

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
    let (up, _) = crate::upgrade::to_v32(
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

/// Draft 7 section 8.3: "All other properties in a "$ref" object MUST be ignored." 2019-09 applies them.
#[test]
fn draft_07_ignores_what_stands_beside_a_ref() {
    let upgraded = |draft: &str| {
        let mut diags = crate::diag::Diagnostics::default();
        let lines = json!({"$ref": "#/components/schemas/Lines", "maxItems": 2, "description": "The lines"});
        let schemas = json!({"schemas": {
            "Order": {"$schema": draft, "type": "object", "properties": {"lines": lines}},
            "Lines": {"type": "array", "items": {"type": "string"}}
        }});
        let (up, _) =
            crate::upgrade::to_v32(common::spec("3.1.0", &json!({}), &schemas), &mut diags).expect("upgrades");
        let warnings: Vec<String> = diags.0.iter().map(|d| d.pointer.to_string()).collect();
        (up["components"]["schemas"]["Order"]["properties"]["lines"].clone(), warnings)
    };
    let (lines, warnings) = upgraded("http://json-schema.org/draft-07/schema#");
    assert_eq!(lines, json!({"$ref": "#/components/schemas/Lines", "description": "The lines"}));
    assert_eq!(warnings, ["/components/schemas/Order/properties/lines/maxItems"]);
    let (lines, warnings) = upgraded("https://json-schema.org/draft/2019-09/schema");
    assert_eq!(lines["maxItems"], json!(2));
    assert!(warnings.is_empty(), "{warnings:?}");
}
