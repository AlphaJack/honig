use assert_matches::assert_matches;

use super::keywords::{MAX_SCHEMA_DEPTH, asserts_nothing};
use super::*;
use crate::ir::types::Evaluated;
use crate::json::Pointer;
use serde_json::json;

fn build(schemas: &Value) -> TypeSpace {
    let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}));
    let mut d = Diagnostics::default();
    let mut b = Builder::new(&doc, &mut d, Reserved::default());
    b.components();
    b.finish()
}

fn by_name<'a>(s: &'a TypeSpace, n: &str) -> &'a TypeDef {
    s.defs.iter().find(|d| d.name == Name::new(n)).unwrap_or_else(|| panic!("no {n}"))
}

/// Returns the keywords that generated code cannot check in the schema `S`.
fn unchecked(schema: &Value) -> String {
    let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": {"S": schema}}}));
    let mut d = Diagnostics::default();
    let mut b = Builder::new(&doc, &mut d, Reserved::default());
    b.components();
    b.finish();
    d.iter()
        .filter_map(|x| {
            x.message
                .strip_prefix("generated code does not check this schema: ")?
                .strip_suffix(". Check them in your code")
        })
        .collect()
}

/// A keyword that a type or a generated check covers is checked; beside it, one that none covers is still
/// reported. The same keyword where nothing covers it is reported too.
#[test]
fn a_held_keyword_hides_no_other() {
    let held = [
        json!({"type": "object", "dependentRequired": {"a": ["b"]}}),
        json!({"type": "object", "propertyNames": {"maxLength": 3}}),
        json!({"propertyNames": {"maxLength": 3}}),
        json!({"type": "object", "patternProperties": {"^a": {"type": "string"}}, "additionalProperties": false}),
        json!({"type": "object", "patternProperties": {"^a": {"type": "string"}}}),
        json!({"type": "object", "dependentSchemas": {"a": {}}}),
        json!({"type": "object", "properties": {"a": {}}, "unevaluatedProperties": false}),
        json!({"type": "array", "prefixItems": [{}], "unevaluatedItems": false}),
    ];
    for mut s in held {
        // A keyword of objects passes every array: the array keeps nothing unchecked.
        let extra = if s["type"] == "array" { "" } else { "dependencies" };
        if !extra.is_empty() {
            s[extra] = json!({"a": ["b"]});
        }
        assert_eq!(unchecked(&s), extra, "{s}");
    }
    let dynamic = json!([{"$dynamicRef": "#m"}]);
    let uncovered = [
        // A keyword of objects beside `type: string` passes every value: nothing to check.
        (json!({"type": "string", "dependentRequired": {"a": ["b"]}}), ""),
        (json!({"type": "string", "propertyNames": {"maxLength": 3}}), ""),
        (json!({"type": "string", "patternProperties": {"^a": {}}}), ""),
        (json!({"type": "object", "allOf": dynamic, "unevaluatedProperties": false}), "unevaluatedProperties"),
        (json!({"type": "array", "allOf": dynamic, "unevaluatedItems": false}), "unevaluatedItems"),
    ];
    for (s, keyword) in uncovered {
        assert_eq!(unchecked(&s), keyword, "{s}");
    }
}

/// An integer enum's variants are named by their values, or by `x-enum-varnames` when it names each: a list by
/// position or an object from value to name.
#[test]
fn integer_variants_are_named_by_value() {
    let s = build(
        &json!({"E": {"type": "integer", "enum": [0, -1, 1]}, "F": {"type": "integer", "enum": [1, 2], "x-enum-varnames": ["One", "Two"]},
            "G": {"type": "integer", "enum": [1, 2], "x-enum-varnames": {"2": "Two", "1": "One"}}}),
    );
    let names = |n: &str| {
        let Kind::IntEnum(vs) = &by_name(&s, n).kind else { panic!("{n}: an integer enum") };
        vs.iter().map(|(name, _)| name.key()).collect::<Vec<_>>()
    };
    assert_eq!(names("E"), ["N0", "Minus1", "N1"]);
    assert_eq!(names("F"), ["One", "Two"]);
    assert_eq!(names("G"), ["One", "Two"]);
}

/// A string value with a leading sign is named for the sign, so `-name` is the descending `MinusName` and `+2` is
/// `Plus2`.
#[test]
fn signed_string_variants_are_named_by_their_sign() {
    let s = build(&json!({"Sort": {"type": "string", "enum": ["name", "-name", "+rating", "rating", "-", "-1"]}}));
    let Kind::StrEnum(vs) = &by_name(&s, "Sort").kind else { panic!("a string enum") };
    let names: Vec<String> = vs.iter().map(|v| v.name.key()).collect();
    assert_eq!(names, ["Name", "MinusName", "PlusRating", "Rating", "Minus", "Minus1"]);
    let s = build(&json!({"Step": {"type": "string", "enum": ["+2", "2", "-_", "_"]}}));
    let Kind::StrEnum(vs) = &by_name(&s, "Step").kind else { panic!("a string enum") };
    let names: Vec<String> = vs.iter().map(|v| v.name.key()).collect();
    assert_eq!(names, ["Plus2", "N2", "Minus", "Value"]);
}

/// Two aliases that contain each other cannot be `type` aliases: each becomes a newtype.
#[test]
fn aliases_in_a_cycle_become_newtypes() {
    let list = |of: &str| json!({"type": "array", "items": {"$ref": format!("#/components/schemas/{of}")}});
    let s = build(&json!({"A": list("B"), "B": list("A")}));
    assert_matches!(by_name(&s, "A").kind, Kind::Newtype(_));
    assert_matches!(by_name(&s, "B").kind, Kind::Newtype(_));
}

/// An `enum` without `type` has the type of each of its values. A list or an object among them is one too: the
/// `enum` is not typed as its first scalar, which would refuse the list. Its type is a union of one constant per
/// value.
#[test]
fn an_untyped_enum_has_the_type_of_each_value() {
    let o = json!({"enum": [6, "foo", [], true, {"foo": 12}, 7, null]});
    let (types, nullable) = type_set(o.as_object().unwrap());
    assert_eq!(types, ["integer", "string", "array", "boolean", "object"]);
    assert!(nullable);
    let s =
        build(&json!({"Mixed": {"type": "object", "properties": {"v": {"enum": [6, "foo", [], true, {"foo": 12}]}}}}));
    let Kind::Struct(mixed) = &by_name(&s, "Mixed").kind else { panic!("a struct") };
    let Ty::Named(field) = &mixed.fields[0].ty else { panic!("{:?}", mixed.fields[0].ty) };
    let Kind::Union(union) = &s.get(*field).kind else { panic!("a union") };
    let unit = |t: &Ty| matches!(t, Ty::Named(id) if matches!(s.get(*id).kind, Kind::Const(_)));
    let consts = union.variants.iter().filter(|variant| unit(&variant.ty));
    assert_eq!(consts.count(), 5);
}

#[test]
fn a_component_pointing_at_a_bundled_schema_names_it() {
    let doc = Doc::new(json!({"openapi": "3.2.0",
        "components": {"schemas": {
            "Page": {"$ref": "#/x-ext/a1"},
            "Item": {"$ref": "#/x-ext/b2"},
            "Again": {"$ref": "#/x-ext/b2"},
            "Jar": {"$ref": "#/x-ext/c3"},
            "Product": {"$ref": "#/x-ext/d4"}
        }},
        "x-ext": {
            "a1": {"type": "object", "properties": {"items": {"type": "array", "items": {"$ref": "#/x-ext/b2"}}}},
            "b2": {"type": "object", "properties": {"id": {"type": "string"}}},
            "c3": {"type": "object", "properties": {"kind": {"type": "string"}}},
            "d4": {"oneOf": [{"$ref": "#/x-ext/b2"}, {"$ref": "#/x-ext/c3"}], "discriminator": {"propertyName": "kind"}}
        }
    }));
    let mut d = Diagnostics::default();
    let mut b = Builder::new(&doc, &mut d, Reserved::default());
    b.components();
    let s = b.finish();
    let names: Vec<&Name> = s.defs.iter().map(|d| &d.name).collect();
    assert_eq!(names, ["Page", "Item", "Again", "Jar", "Product"].map(Name::new).iter().collect::<Vec<_>>());
    let Kind::Struct(page) = &by_name(&s, "Page").kind else { panic!() };
    assert_eq!(page.fields[0].ty, Ty::Vec(Box::new(Ty::Named(TypeId(1)))));
    assert_matches!(by_name(&s, "Again").kind, Kind::Alias(Ty::Named(TypeId(1))));
    // The implicit discriminator mapping is the name of the component and not the pointer of the bundler.
    let Kind::Union(product) = &by_name(&s, "Product").kind else { panic!() };
    let variants: Vec<(Name, &[String])> =
        product.variants.iter().map(|v| (v.name.clone(), v.tags.as_slice())).collect();
    assert_eq!(variants, [(Name::new("Item"), &["Item".to_owned()][..]), (Name::new("Jar"), &["Jar".to_owned()][..])]);
}

/// A union of unions: each layer contains the two before it, so 2^40 paths reach the bottom. Each kind is found
/// once, and `Top` tells a text from a number however deep the text is.
#[test]
fn a_union_of_unions_finds_each_kind_once() {
    let mut schemas = serde_json::Map::new();
    schemas.insert("U0".into(), json!({"type": "string", "minLength": 1}));
    schemas.insert("U1".into(), json!({"type": "string", "maxLength": 9}));
    for i in 2..40 {
        let r = |j: usize| json!({"$ref": format!("#/components/schemas/U{j}")});
        schemas.insert(format!("U{i}"), json!({"anyOf": [r(i - 1), r(i - 2)]}));
    }
    schemas.insert("Top".into(), json!({"anyOf": [{"$ref": "#/components/schemas/U39"}, {"type": "integer"}]}));
    let s = build(&Value::Object(schemas));
    let Kind::Union(top) = &by_name(&s, "Top").kind else { panic!("{:?}", by_name(&s, "Top").kind) };
    assert_eq!(top.mode, UnionMode::ByKind);
}

#[test]
fn struct_fields_and_inline_types() {
    let s = build(&json!({"Product": {"type": "object", "required": ["id"], "properties": {
        "id": {"type": "integer", "format": "int64"},
        "kind": {"type": "string", "enum": ["candle", "jar"]},
        "nick": {"type": ["string", "null"]}
    }}}));
    let Kind::Struct(st) = &by_name(&s, "Product").kind else { panic!() };
    assert_eq!(st.fields[0].ty, Ty::Leaf(Leaf::Int(Int::I64)));
    assert!(st.fields[0].required);
    assert_matches!(by_name(&s, "ProductKind").kind, Kind::StrEnum(_) | Kind::IntEnum(_));
    assert_eq!(st.fields[2].ty, Ty::Option(Box::new(Ty::Leaf(Leaf::String))));
}

#[test]
fn discriminated_union() {
    let s = build(&json!({
        "Product": {"oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
                "discriminator": {"propertyName": "kind", "mapping": {"d": "#/components/schemas/Candle"}}},
        "Candle": {"type": "object", "properties": {"kind": {"type": "string"}}},
        "Jar": {"type": "object", "properties": {"kind": {"type": "string"}}}
    }));
    let Kind::Union(u) = &by_name(&s, "Product").kind else { panic!() };
    assert_eq!(u.mode, UnionMode::Tagged { property: "kind".into(), default: None });
    assert_eq!(u.variants[0].tags, ["d"]);
    assert_eq!(u.variants[1].tags, ["Jar"]);
}

/// A discriminator hints which branch to try. When two branches share a tag value it picks neither, and every branch
/// with that value must still be tried.
#[test]
fn a_tag_value_of_two_branches_does_not_dispatch() {
    let item = |roles: Value| {
        json!({"type": "object", "required": ["type", "role"], "properties": {
            "type": {"type": "string", "enum": ["message"]},
            "role": {"type": "string", "enum": roles},
        }})
    };
    let s = build(&json!({
        "Item": {"oneOf": [{"$ref": "#/components/schemas/Sent"}, {"$ref": "#/components/schemas/Received"}],
                "discriminator": {"propertyName": "type"}},
        "Sent": item(json!(["customer", "staff"])),
        "Received": item(json!(["assistant"])),
    }));
    let Kind::Union(u) = &by_name(&s, "Item").kind else { panic!() };
    assert_eq!(u.mode, UnionMode::Tagged { property: "role".into(), default: None });
    assert_eq!(u.variants[0].tags, ["customer", "staff"]);
    assert_eq!(u.variants[1].tags, ["assistant"]);
}

#[test]
fn recursion_is_boxed() {
    let s = build(&json!({"Node": {"type": "object", "properties": {
        "next": {"$ref": "#/components/schemas/Node"},
        "children": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}}
    }}}));
    let Kind::Struct(st) = &by_name(&s, "Node").kind else { panic!() };
    assert_matches!(st.fields[0].ty, Ty::Indirect(_));
    assert_matches!(st.fields[1].ty, Ty::Vec(_));
}

#[test]
fn all_of_merges() {
    let s = build(&json!({
        "Base": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}},
        "Ext": {"allOf": [{"$ref": "#/components/schemas/Base"}, {"properties": {"x": {"type": "boolean"}}}]}
    }));
    let Kind::Struct(st) = &by_name(&s, "Ext").kind else { panic!() };
    assert_eq!(st.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), ["id", "x"].map(Name::new));
    assert!(st.fields[0].required);
}

#[test]
fn kinds_and_recursive_alias() {
    let s = build(&json!({
        "Id": {"type": ["string", "integer"]},
        "Tree": {"type": "array", "items": {"$ref": "#/components/schemas/Tree"}}
    }));
    let Kind::Union(u) = &by_name(&s, "Id").kind else { panic!() };
    assert_eq!(u.mode, UnionMode::ByKind);
    assert_matches!(by_name(&s, "Tree").kind, Kind::Newtype(_));
}

/// Each JSON value has the `type` keyword of its kind: a number with a zero fraction written as `2.0` is a number.
#[test]
fn a_value_has_the_type_keyword_of_its_kind() {
    let values = [json!(null), json!(true), json!(2), json!(2.0), json!("a"), json!([]), json!({})];
    let keywords: Vec<_> = values.iter().map(|v| keywords::value_kind(v).keyword()).collect();
    let want = ["null", "boolean", "integer", "number", "string", "array", "object"].map(Some);
    assert_eq!(keywords, want);
    assert_eq!(JsonKind::Any.keyword(), None);
}

/// A schema of descriptive keywords accepts every value: `example`, `summary` and `externalDocs` assert nothing.
#[test]
fn descriptive_keywords_assert_nothing() {
    let docs = json!({"example": 1, "summary": "Any value", "externalDocs": {"url": "https://example.com/values"}});
    assert!(asserts_nothing(&docs));
    assert!(!asserts_nothing(&json!({"example": 1, "minimum": 0})));
}

/// An `if` without `then` or `else` asserts nothing: no type for it and no check.
#[test]
fn a_lone_if_is_no_check() {
    let space = build(&json!({"S": {"type": "array", "if": {"contains": {"const": "a"}}}}));
    assert_eq!(space.defs.iter().map(|d| &d.name).collect::<Vec<_>>(), [&Name::new("S")]);
}

/// Returns each diagnostic of building `schemas`: its pointer and its message.
fn diagnostics(schemas: &Value) -> Vec<(String, String)> {
    let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}));
    let mut d = Diagnostics::default();
    let mut b = Builder::new(&doc, &mut d, Reserved::default());
    b.components();
    b.finish();
    d.iter().map(|x| (x.pointer.to_string(), x.message.clone())).collect()
}

/// Runs `check` on a builder of a document with the components `schemas`, before it builds them.
fn with_builder(schemas: &Value, check: impl FnOnce(&mut Builder<'_>)) {
    let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}));
    let mut d = Diagnostics::default();
    check(&mut Builder::new(&doc, &mut d, Reserved::default()));
}

/// Returns the type of the property `wire` of the struct `name`.
fn field_ty<'a>(s: &'a TypeSpace, name: &str, wire: &str) -> &'a Ty {
    let Kind::Struct(st) = &by_name(s, name).kind else { panic!("{name}: a struct") };
    &st.fields.iter().find(|f| f.wire == wire).unwrap_or_else(|| panic!("no {wire}")).ty
}

/// A component renamed for a clash says which component keeps the name.
#[test]
fn a_renamed_component_names_the_one_that_keeps_its_name() {
    let diags =
        diagnostics(&json!({"Product": {"type": "string"}, "order": {"type": "string"}, "Order": {"type": "integer"}}));
    let renamed: Vec<_> = diags.iter().filter(|(p, _)| p.starts_with("/components/schemas/")).collect();
    assert!(
        renamed
            .iter()
            .any(|(_, m)| m.contains("`/components/schemas/Order`") || m.contains("`/components/schemas/order`")),
        "{diags:#?}"
    );
}

/// An object of `x-enum-varnames` that names some values warns about the others.
#[test]
fn enum_names_that_miss_a_value_warn() {
    let diags = diagnostics(&json!({"E": {"type": "integer", "enum": [1, 2], "x-enum-varnames": {"1": "One"}}}));
    let at = "/components/schemas/E/x-enum-varnames";
    assert!(diags.iter().any(|(p, m)| p == at && m.contains("names no value 2")), "{diags:#?}");
}

/// A JSON string is a newtype that decodes its text. A `const` one is a constant: no newtype.
#[test]
fn only_a_newtype_decodes_its_json_text() {
    let content =
        json!({"type": "string", "contentMediaType": "application/json", "contentSchema": {"type": "integer"}});
    let mut fixed = content.clone();
    fixed["const"] = json!("1");
    let s = build(&json!({"Text": content, "Fixed": fixed,
        "Order": {"type": "object", "properties": {"text": content, "fixed": fixed}}}));
    for (name, json_text) in [("Text", true), ("Fixed", false), ("OrderText", true), ("OrderFixed", false)] {
        assert_eq!(matches!(by_name(&s, name).kind, Kind::JsonText(_)), json_text, "{name}");
    }
}

/// A schema nested deeper than the bounds is typed and checked no further. The bounds themselves are in.
#[test]
fn a_schema_at_the_depth_bound_is_still_read() {
    with_builder(&json!({"Code": {"minLength": 1}}), |b| {
        assert!(b.evaluation::<Evaluated>(&json!(true), MAX_SCHEMA_DEPTH, None).is_some());
        assert!(b.evaluation::<Evaluated>(&json!(true), MAX_SCHEMA_DEPTH + 1, None).is_none());
        let min = |s: Value, depth: usize| b.constraints_at(&s, depth, &Pointer::from_escaped("/x")).min_length;
        assert_eq!(min(json!({"minLength": 1}), MAX_SCHEMA_DEPTH), Some(1));
        assert_eq!(min(json!({"minLength": 1}), MAX_SCHEMA_DEPTH + 1), None);
        let last = MAX_SCHEMA_DEPTH;
        assert_eq!(min(json!({"allOf": [{"minLength": 1}]}), last), None, "a member is one level deeper");
        assert_eq!(min(json!({"$ref": "#/components/schemas/Code"}), last), None, "a target is one level deeper");
        assert_eq!(min(json!({"anyOf": [{"type": "string", "minLength": 1}, {"type": "null"}]}), last), None);
        let items = b
            .constraints_at(&json!({"type": "array", "items": {"minLength": 1}}), last, &Pointer::from_escaped("/x"))
            .items;
        assert!(items.is_none(), "{items:?}");
        b.depth = MAX_TYPE_DEPTH;
        assert_eq!(
            b.ty(&json!({"type": "string"}), &Pointer::from_escaped("/x"), &Name::new("X")),
            Ty::Leaf(Leaf::String)
        );
        b.depth = MAX_TYPE_DEPTH + 1;
        assert_matches!(b.ty(&json!({"type": "string"}), &Pointer::from_escaped("/y"), &Name::new("Y")), Ty::Named(_));
    });
}

/// A `default` that no Rust literal writes is dropped with a warning.
#[test]
fn a_scalar_default_of_a_format_is_not_applied() {
    let schemas = json!({"Order": {"type": "object", "properties": {"on": {"type": "string", "format": "date", "default": "2026-01-01"}}}});
    let diags = diagnostics(&schemas);
    assert!(diags.iter().any(|(_, m)| m.contains("no Rust literal of the type of the field writes it")), "{diags:#?}");
    let s = build(&schemas);
    let Kind::Struct(st) = &by_name(&s, "Order").kind else { panic!() };
    assert_eq!(st.fields[0].default, None);
}

/// The `xml.name` of a body's schema is found through its `allOf` members.
#[test]
fn the_xml_name_of_a_root_goes_through_all_of() {
    with_builder(&json!({"Order": {"type": "object", "xml": {"name": "order"}}}), |b| {
        let root =
            b.root_xml(&json!({"allOf": [{"$ref": "#/components/schemas/Order"}, {"description": "An order."}]}));
        assert_eq!(root.name.as_deref(), Some("order"));
    });
}

/// A type of yours inline warns once, also beside the warnings of other schemas.
#[test]
fn an_inline_type_of_yours_warns() {
    let diags = diagnostics(&json!({"A": {"type": "integer", "enum": [1, 2], "x-enum-varnames": ["One", "Two"]},
        "B": {"type": "object", "properties": {"sku": {"type": "string", "x-rust-type": "crate::Sku"}}}}));
    let at = "/components/schemas/B/properties/sku/x-rust-type";
    assert_eq!(diags.iter().filter(|(p, _)| p == at).count(), 1, "{diags:#?}");
}

/// A reference to a named type that accepts `null` accepts it too.
#[test]
fn a_reference_to_a_nullable_type_is_optional() {
    let s = build(&json!({"Size": {"type": ["string", "null"], "enum": ["s", "m", null]},
        "Order": {"type": "object", "required": ["size"], "properties": {"size": {"$ref": "#/components/schemas/Size"}}}}));
    assert_matches!(field_ty(&s, "Order", "size"), Ty::Option(_));
}

/// An object without properties types its values; a schema of no kind takes any value.
#[test]
fn an_object_without_properties_is_a_map() {
    let s = build(&json!({"Order": {"type": "object", "properties": {
        "meta": {"type": "object", "additionalProperties": {}},
        "tags": {"type": "object", "additionalProperties": {"type": "string"}},
        "bag": {"type": "object"},
        "any": {},
        "mixed": {"enum": ["a", 1.5]},
        "text": {"type": "string", "properties": {"a": {}}}
    }}}));
    for (wire, ty) in [
        ("meta", "Map(Leaf(Any))"),
        ("tags", "Map(Leaf(String))"),
        ("bag", "Map(Leaf(Any))"),
        ("any", "Leaf(Any)"),
        ("text", "Leaf(String)"),
    ] {
        assert_eq!(format!("{:?}", field_ty(&s, "Order", wire)), ty, "{wire}");
    }
    assert_matches!(by_name(&s, "OrderMixed").kind, Kind::Union(_), "no string enum: 1.5 is a number");
}

/// `$dynamicRef` `#/components/schemas/Tree` resolves where evaluation came from when another resource declares the
/// anchor of `Tree` and reaches it: its type is any value and its schema goes unchecked.
#[test]
fn a_dynamic_reference_that_varies_takes_any_value() {
    let tree = json!({"$id": "https://example.com/tree", "$dynamicAnchor": "node", "type": "object",
        "properties": {"children": {"type": "array", "items": {"$dynamicRef": "#/components/schemas/Tree"}}},
        "$defs": {"label": {"type": "string"}}});
    let varies = |other: Value| {
        let schemas = json!({"Tree": tree, "Other": other, "Label": {"type": "string"}});
        let s = build(&schemas);
        let Ty::Vec(item) = field_ty(&s, "Tree", "children") else { panic!("a list") };
        let unchecked =
            diagnostics(&schemas).iter().any(|(p, m)| p == "/components/schemas/Tree" && m.contains("does not check"));
        (**item == Ty::Leaf(Leaf::Any), unchecked)
    };
    let declares = |r: &str| json!({"$id": "https://example.com/other", "$dynamicAnchor": "node", "$ref": r});
    assert_eq!(varies(declares("#/components/schemas/Tree")), (true, true), "reaches the target");
    assert_eq!(varies(declares("#/components/schemas/Tree/$defs/label")), (true, true), "reaches inside the target");
    assert_eq!(varies(declares("#/components/schemas/Label")), (false, false), "reaches elsewhere");
    assert_eq!(varies(json!({"$id": "https://example.com/other", "$dynamicAnchor": "node"})), (false, false));
}

/// The anchor of a `$dynamicRef` is the one that its target declares, by a pointer or by the anchor's name.
#[test]
fn a_bookend_is_the_anchor_of_the_target() {
    with_builder(
        &json!({"Tree": {"$dynamicAnchor": "node"}, "Leaf": {"$anchor": "leaf", "$dynamicAnchor": "node"}}),
        |b| {
            let tree = Some(Pointer::from_escaped("/components/schemas/Tree"));
            assert_eq!(b.bookend("#/components/schemas/Tree"), (tree, Some("node".to_owned())));
            assert_eq!(b.bookend("#node").1, Some("node".to_owned()));
            assert_eq!(b.bookend("#leaf"), (Some(Pointer::from_escaped("/components/schemas/Leaf")), None));
        },
    );
}

/// An `allOf` member without `if` keeps its keywords beside a conditional union: its `dependentSchemas` are checked
/// with those of the schema.
#[test]
fn a_member_without_if_keeps_its_keywords_beside_a_conditional_union() {
    let order = json!({
        "type": "object",
        "properties": {"kind": {"type": "string"}, "coupon": {"type": "string"}, "discount": {"type": "integer"}},
        "if": {"properties": {"kind": {"const": "sale"}}, "required": ["kind"]},
        "then": {"required": ["coupon"]},
        "dependentSchemas": {"coupon": {"required": ["discount"]}},
        "allOf": [{"dependentSchemas": {"discount": {"required": ["coupon"]}}}],
    });
    with_builder(&json!({"Order": order}), |b| {
        let c = b.constraints(&order, &Pointer::from_escaped("/components/schemas/Order"));
        let names: Vec<_> = c.dependent_schemas.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["coupon", "discount"]);
    });
}

/// A `oneOf` with a discriminator counts the branches a value decodes as only when two branches share a `type`.
#[test]
fn only_branches_of_one_type_are_counted() {
    let method = json!({"properties": {"method": {"type": "string"}}, "required": ["method"]});
    let mut card = method.clone();
    card["type"] = json!("object");
    let mut cash = method;
    cash["type"] = json!("array");
    let payment = |second: &str| {
        json!({"oneOf": [{"$ref": "#/components/schemas/Card"}, {"$ref": format!("#/components/schemas/{second}")}],
            "discriminator": {"propertyName": "method"}})
    };
    let schemas = json!({"Card": card, "Voucher": card, "Cash": cash});
    with_builder(&schemas, |b| {
        assert!(b.counted_one_of(&payment("Voucher")).is_some(), "two objects");
        assert!(b.counted_one_of(&payment("Cash")).is_none(), "an object and an array");
    });
}

/// An `enum` with a value that is no string is no string enum, even under `type: string`.
#[test]
fn a_string_enum_has_only_strings() {
    let s = build(&json!({"Code": {"type": "string", "enum": ["a", 1]}}));
    assert!(!matches!(by_name(&s, "Code").kind, Kind::StrEnum(_)), "{:?}", by_name(&s, "Code").kind);
}

/// `properties` make an object of a schema without `type` only: a string with `properties` is a string.
#[test]
fn properties_beside_another_type_make_no_struct() {
    let s = build(&json!({"Label": {"type": "string", "properties": {"text": {}}}}));
    assert!(!matches!(by_name(&s, "Label").kind, Kind::Struct(_)), "{:?}", by_name(&s, "Label").kind);
}

/// Whole numbers listed under `type: number` are no integer enum: the field is no type of its own.
#[test]
fn whole_numbers_of_a_number_type_are_no_int_enum() {
    let s = build(&json!({"Order": {"type": "object", "properties": {"size": {"type": "number", "enum": [1, 2]}}}}));
    assert!(!matches!(field_ty(&s, "Order", "size"), Ty::Named(_)), "{:?}", field_ty(&s, "Order", "size"));
}

/// `additionalProperties` types the values of a map unless patterns that no type stores judge some names: then each
/// value is any value and the check judges it.
#[test]
fn additional_properties_type_a_map_without_patterns() {
    let s = build(&json!({"Order": {"type": "object", "properties": {
        "labels": {"type": "object", "additionalProperties": {"type": "string"}},
        "codes": {"type": "object", "additionalProperties": {"type": "string"},
            "patternProperties": {"(": {"type": "integer"}}}
    }}}));
    for (wire, ty) in [("labels", "Map(Leaf(String))"), ("codes", "Map(Leaf(Any))")] {
        assert_eq!(format!("{:?}", field_ty(&s, "Order", wire)), ty, "{wire}");
    }
}

/// A member of `allOf` under a property whose name has a `/` is numbered by the text of its schema too.
#[test]
fn a_member_under_a_name_with_a_slash_is_ranked() {
    let order = json!({"properties": {"a/b": {"allOf": [{"minLength": 1}, {"maxLength": 1}]}}});
    with_builder(&json!({"Order": order}), |b| {
        b.components();
        let at = Pointer::from_escaped("/components/schemas/Order/properties/a~1b/allOf/0/not");
        assert_eq!(b.subschema_name(&at).pascal(), "OrderABAllOf1Not");
    });
}
