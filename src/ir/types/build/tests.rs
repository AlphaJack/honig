use assert_matches::assert_matches;

use super::*;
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
    let unheld = [
        // A keyword of objects beside `type: string` passes every value: nothing to check.
        (json!({"type": "string", "dependentRequired": {"a": ["b"]}}), ""),
        (json!({"type": "string", "propertyNames": {"maxLength": 3}}), ""),
        (json!({"type": "string", "patternProperties": {"^a": {}}}), ""),
        (json!({"type": "object", "allOf": dynamic, "unevaluatedProperties": false}), "unevaluatedProperties"),
        (json!({"type": "array", "allOf": dynamic, "unevaluatedItems": false}), "unevaluatedItems"),
    ];
    for (s, keyword) in unheld {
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

/// A string value with a leading sign is named for the sign, so `-name` is the descending `MinusName`.
#[test]
fn signed_string_variants_are_named_by_their_sign() {
    let s = build(&json!({"Sort": {"type": "string", "enum": ["name", "-name", "+rating", "rating", "-", "-1"]}}));
    let Kind::StrEnum(vs) = &by_name(&s, "Sort").kind else { panic!("a string enum") };
    let names: Vec<String> = vs.iter().map(|v| v.name.key()).collect();
    assert_eq!(names, ["Name", "MinusName", "PlusRating", "Rating", "Minus", "Minus1"]);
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
