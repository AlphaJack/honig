//! Schema rewrites that the builder types instead of the schema as written. That is the request view without
//! `readOnly` requirements and `if`/`then`/`else` on one property as the `oneOf` that it means.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::json;
use crate::json::{Fields, Keyword};

/// Returns the values that an `if` tests: `{properties: {P: {const: V}}}` or a string
/// `enum` with an optional `required: [P]`. Returns (P, values).
pub(crate) fn tested_value(cond: &Value) -> Option<(String, Vec<String>)> {
    let c = cond.as_object()?;
    if c.keys().any(|k| !matches!(Keyword::of(k), Some(Keyword::Properties | Keyword::Required | Keyword::Type))) {
        return None;
    }
    let props = c.keyword(Keyword::Properties)?.as_object()?;
    let [(p, test)] = props.iter().collect::<Vec<_>>()[..] else { return None };
    let values = match (test.keyword(Keyword::Const), test.keyword(Keyword::Enum).and_then(Value::as_array)) {
        (Some(Value::String(v)), _) => vec![v.clone()],
        (None, Some(values)) if !values.is_empty() => {
            values.iter().map(json::owned_str).collect::<Option<Vec<String>>>()?
        }
        _ => return None,
    };
    Some((p.clone(), values))
}

/// Is a `then` or `else` one that the branches of a union can hold? A keyword other than `properties` and `required`
/// (`maxProperties`, `not`) would be dropped by them: the conditional then stays a runtime check as written.
fn plain(t: Option<&Value>) -> bool {
    match t {
        None | Some(Value::Bool(true)) => true,
        Some(Value::Object(t)) => t
            .keys()
            .all(|k| matches!(Keyword::of(k), Some(Keyword::Properties | Keyword::Required)) || json::describes(k)),
        Some(_) => false,
    }
}

/// Marks the branch a conditional union falls back to: values no `if` tests.
pub(crate) const FALLBACK: &str = "x-honig-fallback";

/// Returns `if {P: const V} then {...} else {...}` on the schema itself or in
/// `allOf` members that all test the same property. It becomes the equivalent `oneOf`.
/// There is one branch per tested value set (base properties plus that `then` with `P`
/// pinned to the values). An `Else` branch accepts every other value with
/// the base properties plus the `else` of a lone conditional. `else: false`
/// leaves no fallback. Conditions that cannot be typed stay with runtime
/// validation.
pub(crate) fn conditional_union(o: &serde_json::Map<String, Value>) -> Option<Value> {
    let mut pairs: Vec<(&Value, Option<&Value>, Option<&Value>)> = vec![];
    if let Some(i) = o.keyword(Keyword::If) {
        pairs.push((i, o.keyword(Keyword::Then), o.keyword(Keyword::Else)));
    }
    let members = o.keyword(Keyword::AllOf).and_then(Value::as_array);
    let conditional = |m: &Value| {
        m.as_object().is_some_and(|m| {
            m.has(Keyword::If)
                && m.keys().all(|k| matches!(Keyword::of(k), Some(Keyword::If | Keyword::Then | Keyword::Else)))
        })
    };
    for m in members.into_iter().flatten().filter(|m| conditional(m)) {
        pairs.push((m.keyword(Keyword::If)?, m.keyword(Keyword::Then), m.keyword(Keyword::Else)));
    }
    if pairs.is_empty() {
        return None;
    }
    // With several conditionals the `else` of each applies to the values of every other one: they stay runtime
    // checks.
    let otherwise = match pairs.as_slice() {
        [(_, _, e)] => *e,
        _ if pairs.iter().any(|(_, _, e)| e.is_some_and(|e| *e != Value::Bool(true))) => return None,
        _ => None,
    };
    let mut prop = None;
    let mut branches: Vec<(Vec<String>, Option<&Value>)> = vec![];
    let mut seen_values = BTreeSet::new();
    for (cond, then, _) in &pairs {
        let (p, values) = tested_value(cond)?;
        if prop.as_ref().is_some_and(|q| *q != p) || !values.iter().all(|v| seen_values.insert(v.clone())) {
            return None;
        }
        prop = Some(p);
        branches.push((values, *then));
    }
    let prop = prop?;
    // An `if` passes when the property it tests is absent, and its `then` applies. A union would take the fallback
    // branch instead: so only a property that is always there is a tag.
    let requires = |v: Option<&Value>| {
        v.and_then(Value::as_array).is_some_and(|r| r.iter().any(|x| x.as_str() == Some(prop.as_str())))
    };
    if !requires(o.keyword(Keyword::Required))
        && !pairs.iter().all(|(cond, ..)| requires(cond.keyword(Keyword::Required)))
    {
        return None;
    }
    if !pairs
        .iter()
        .all(|(_, then, otherwise)| plain(*then) && (plain(*otherwise) || *otherwise == Some(&Value::Bool(false))))
    {
        return None;
    }
    let mut base = o.clone();
    for k in [Keyword::If, Keyword::Then, Keyword::Else] {
        base.remove(k.as_str());
    }
    if let Some(rest) = members.map(|ms| ms.iter().filter(|m| !conditional(m)).cloned().collect::<Vec<_>>()) {
        if rest.is_empty() {
            base.remove(Keyword::AllOf.as_str());
        } else {
            base.insert(Keyword::AllOf.as_str().into(), Value::Array(rest));
        }
    }
    base.entry(Keyword::Type.as_str()).or_insert_with(|| Value::String("object".into()));
    let branch = |extra: Option<&Value>, pin: Option<&[String]>| branch(&base, &prop, extra, pin);
    let mut one_of: Vec<Value> = branches.iter().map(|(values, then)| branch(*then, Some(values))).collect();
    if otherwise != Some(&Value::Bool(false)) {
        let mut fallback = branch(otherwise, None);
        if let Value::Object(f) = &mut fallback {
            f.insert(FALLBACK.into(), Value::Bool(true));
        }
        one_of.push(fallback);
    }
    Some(serde_json::json!({ Keyword::OneOf.as_str(): one_of }))
}

/// Returns the branch of a conditional union: `base` with the properties and required names of `extra` (a `then` or an
/// `else`) and, with `pin`, `prop` fixed to those values. A property that both describe must meet both.
fn branch(base: &serde_json::Map<String, Value>, prop: &str, extra: Option<&Value>, pin: Option<&[String]>) -> Value {
    let mut b = base.clone();
    let mut props = json::object(&b, Keyword::Properties).cloned().unwrap_or_default();
    let mut required: Vec<Value> = b.keyword(Keyword::Required).and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(t) = extra.and_then(Value::as_object) {
        for (name, schema) in json::object(t, Keyword::Properties).into_iter().flatten() {
            let both = match props.remove(name) {
                Some(own) => serde_json::json!({ Keyword::AllOf.as_str(): [own, schema] }),
                None => schema.clone(),
            };
            props.insert(name.clone(), both);
        }
        required.extend(t.keyword(Keyword::Required).and_then(Value::as_array).cloned().unwrap_or_default());
    }
    if let Some(values) = pin {
        let pinned = match values {
            [v] => serde_json::json!({ Keyword::Const.as_str(): v }),
            _ => serde_json::json!({ Keyword::Type.as_str(): "string", Keyword::Enum.as_str(): values }),
        };
        props.insert(prop.to_owned(), pinned);
        required.push(Value::String(prop.to_owned()));
    }
    let mut seen = BTreeSet::new();
    required.retain(|r| r.as_str().is_some_and(|r| seen.insert(r.to_owned())));
    b.insert(Keyword::Properties.as_str().into(), Value::Object(props));
    b.insert(Keyword::Required.as_str().into(), Value::Array(required));
    Value::Object(b)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn union(schema: &Value) -> Option<Value> {
        conditional_union(schema.as_object().expect("an object"))
    }

    fn person(then: &Value) -> Value {
        json!({"type": "object", "properties": {"kind": {"type": "string"}, "name": {"type": "string", "maxLength": 5}},
            "required": ["kind"], "if": {"properties": {"kind": {"const": "person"}}}, "then": then})
    }

    /// An `if` may state `type` and `required` beside the tested property. Any other keyword tests more than one value.
    #[test]
    fn an_if_tests_one_property_beside_type_and_required() {
        let tested = json!({"type": "object", "required": ["kind"], "properties": {"kind": {"const": "person"}}});
        assert_eq!(tested_value(&tested), Some(("kind".to_owned(), vec!["person".to_owned()])));
        let more = json!({"minProperties": 1, "properties": {"kind": {"const": "person"}}});
        assert_eq!(tested_value(&more), None);
    }

    /// A property that the base and the `then` both describe keeps both of its schemas.
    #[test]
    fn a_property_of_the_then_adds_to_the_one_of_the_base() {
        let schema = person(&json!({"properties": {"name": {"minLength": 1}}}));
        let one_of = union(&schema).expect("a union");
        let name = &one_of["oneOf"][0]["properties"]["name"];
        assert_eq!(name, &json!({"allOf": [{"type": "string", "maxLength": 5}, {"minLength": 1}]}));
    }

    /// An `if` passes when the property it tests is absent: its `then` applies, and no branch of a union says so.
    #[test]
    fn a_tag_that_may_be_absent_is_no_union() {
        let mut schema = person(&json!({"required": ["name"]}));
        assert!(union(&schema).is_some(), "a required tag");
        schema.as_object_mut().expect("an object").remove("required");
        assert!(union(&schema).is_none(), "a tag that may be absent");
        schema["if"]["required"] = json!(["kind"]);
        assert!(union(&schema).is_some(), "an `if` that requires the tag fails without it: the `else` applies");
    }

    /// With two conditionals the `else` of each applies to the values of the other: no union drops it.
    #[test]
    fn an_else_beside_another_conditional_is_no_union() {
        let member = |kind: &str, then: &str| json!({"if": {"properties": {"kind": {"const": kind}}}, "then": {"required": [then]}, "else": {"required": ["z"]}});
        let mut schema = json!({"type": "object", "required": ["kind"], "properties": {"kind": {"type": "string"}},
            "allOf": [member("a", "x"), member("b", "y")]});
        assert!(union(&schema).is_none());
        for m in schema["allOf"].as_array_mut().expect("members") {
            m.as_object_mut().expect("a member").remove("else");
        }
        assert!(union(&schema).is_some(), "without `else` the branches are the union");
    }

    /// Conditionals make a union only when each tests the same property for values of its own.
    #[test]
    fn conditionals_on_two_properties_or_one_value_are_no_union() {
        let member = |property: &str, value: &str, then: &str| json!({"if": {"properties": {property: {"const": value}}}, "then": {"required": [then]}});
        let schema = |members: Value| {
            json!({"type": "object", "required": ["kind", "region"], "allOf": members,
                "properties": {"kind": {"type": "string"}, "region": {"type": "string"}}})
        };
        assert!(union(&schema(json!([member("kind", "a", "x"), member("kind", "b", "y")]))).is_some());
        assert!(union(&schema(json!([member("kind", "a", "x"), member("region", "b", "y")]))).is_none());
        assert!(union(&schema(json!([member("kind", "a", "x"), member("kind", "a", "y")]))).is_none());
    }

    /// A keyword of the `then` that a branch cannot hold leaves the conditional as it is: no limit is dropped.
    #[test]
    fn a_then_with_another_keyword_stays_a_runtime_check() {
        assert!(union(&person(&json!({"properties": {"name": {"minLength": 1}}, "maxProperties": 2}))).is_none());
        assert!(union(&person(&json!({"description": "a person"}))).is_some(), "an annotation drops nothing");
    }

    /// An `if` may require the property that it tests. An empty `enum` tests no value.
    #[test]
    fn the_value_that_an_if_tests() {
        let tested = |cond: Value| tested_value(&cond);
        let kind = Some(("kind".to_owned(), vec!["person".to_owned()]));
        assert_eq!(tested(json!({"properties": {"kind": {"const": "person"}}, "required": ["kind"]})), kind);
        assert_eq!(tested(json!({"properties": {"kind": {"enum": []}}})), None);
    }

    /// An `allOf` member without `if` is no conditional, also when it holds a `then` or an `else` alone.
    #[test]
    fn a_member_without_if_is_no_conditional() {
        let mut schema = person(&json!({"required": ["name"]}));
        schema["allOf"] = json!([{"else": {"required": ["name"]}}]);
        assert!(union(&schema).is_some());
    }

    /// `else: false` leaves no fallback branch.
    #[test]
    fn else_false_leaves_no_fallback() {
        let mut schema = person(&json!({"required": ["name"]}));
        schema["else"] = json!(false);
        let one_of = union(&schema).expect("a union");
        assert_eq!(one_of["oneOf"].as_array().map(Vec::len), Some(1));
        assert_eq!(one_of["oneOf"][0]["properties"]["kind"], json!({"const": "person"}));
    }
}
