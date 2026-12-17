//! A `default` that its own schema refuses: `{maximum: 100, default: 500}`. JSON Schema 2020-12 places no restriction
//! on it and only recommends that it be valid. A field that the sender leaves out would hold a value that no sender
//! could have written, so the default is not applied. Before 3.1 a `default` MUST conform to the `type` of its schema:
//! one of another type is an error there.

use std::collections::BTreeSet;

use honig::__private::json_equal;
use serde_json::Value;

use super::unsatisfiable::{HIGHS, LOWS};
use crate::diag::Diagnostics;
use crate::json::{Doc, Fields, Keyword, Pointer, pointer};
use crate::version::Version;
use crate::walk::{Obj, Visit};

/// Leaves out each `default` of `doc` that its schema refuses, with a warning at its pointer. `source` is the version
/// that the description was written in: before 3.1 a `default` of another `type` is an error. A `default` beside a
/// `$ref` is also checked against the schema that the `$ref` refers to.
pub(crate) fn drop_refused(doc: &mut Value, source: Version, diags: &mut Diagnostics) {
    struct Defaults<'a> {
        source: Version,
        diags: &'a mut Diagnostics,
        beside_ref: Vec<Pointer>,
    }
    impl Visit for Defaults<'_> {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            let Some(default) = s.keyword(Keyword::Default) else { return };
            if refused(s, default, self.source, ptr, self.diags) {
                s.remove(Keyword::Default.as_str());
            } else if s.has(Keyword::Ref) {
                self.beside_ref.push(ptr.to_owned());
            }
        }
    }
    struct Drop(BTreeSet<Pointer>);
    impl Visit for Drop {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            if self.0.contains(ptr) {
                s.remove(Keyword::Default.as_str());
            }
        }
    }
    let mut defaults = Defaults { source, diags, beside_ref: vec![] };
    crate::walk::walk(doc, &mut defaults);
    if defaults.beside_ref.is_empty() {
        return;
    }
    let refs = Doc::new(std::mem::take(doc));
    let dropped = defaults
        .beside_ref
        .into_iter()
        .filter(|ptr| {
            let Some(s) = pointer(&refs.root, ptr) else { return false };
            let target = refs.follow_refs(s.clone(), ptr.clone(), |_, _| {}).map(|(target, _)| target);
            match (target, s.keyword(Keyword::Default)) {
                (Some(Value::Object(target)), Some(default)) => refused(&target, default, source, ptr, diags),
                _ => false,
            }
        })
        .collect();
    *doc = refs.root;
    crate::walk::walk(doc, &mut Drop(dropped));
}

/// Whether the keywords of `s`, the schema at `ptr`, refuse `default`: a warning, or before 3.1 an error for one of
/// another `type`.
fn refused(s: &Obj, default: &Value, source: Version, ptr: &Pointer, diags: &mut Diagnostics) -> bool {
    let at = crate::json::join(ptr, Keyword::Default.as_str());
    if let Some(why) = super::enum_type::type_refuses(s, Keyword::Default, default) {
        if matches!(source, Version::V20 | Version::V30) {
            diags.error(at, why);
            return false;
        }
        diags.warning(
            at,
            format!(
                "the default `{default}` is not applied: its `type` does not allow it. Change the default or the `type`"
            ),
        );
        return true;
    }
    let mut reasons = vec![];
    refusals(s, default, &mut |why| reasons.push(why));
    if reasons.is_empty() {
        return false;
    }
    diags.warning(
        at,
        format!(
            "the default `{default}` is not applied: it {}. Change the default or the schema",
            reasons.join(" and ")
        ),
    );
    true
}

/// Calls `refuse` with why each keyword of `s` beside `type` refuses `default`.
fn refusals(s: &Obj, default: &Value, refuse: &mut impl FnMut(String)) {
    if let Some(Value::Array(values)) = s.keyword(Keyword::Enum)
        && !values.iter().any(|value| json_equal(value, default))
    {
        refuse("is not one of the `enum` values".to_owned());
    }
    if let Some(constant) = s.keyword(Keyword::Const)
        && !json_equal(constant, default)
    {
        refuse(format!("is not the `const` `{constant}`"));
    }
    let bound = |key: Keyword| s.keyword(key).and_then(Value::as_number);
    match default {
        Value::Number(n) => {
            let below = |key: Keyword, exclusive: bool| {
                bound(key).is_some_and(|b| {
                    super::unsatisfiable::less(n, b) || (exclusive && !super::unsatisfiable::less(b, n))
                })
            };
            let above = |key: Keyword, exclusive: bool| {
                bound(key).is_some_and(|b| {
                    super::unsatisfiable::less(b, n) || (exclusive && !super::unsatisfiable::less(n, b))
                })
            };
            for (key, exclusive) in LOWS {
                if below(key, exclusive) {
                    refuse(format!("is below `{}`", key.as_str()));
                }
            }
            for (key, exclusive) in HIGHS {
                if above(key, exclusive) {
                    refuse(format!("is above `{}`", key.as_str()));
                }
            }
        }
        Value::String(text) => size(s, Keyword::MinLength, Keyword::MaxLength, text.chars().count(), refuse),
        Value::Array(items) => size(s, Keyword::MinItems, Keyword::MaxItems, items.len(), refuse),
        Value::Object(members) => size(s, Keyword::MinProperties, Keyword::MaxProperties, members.len(), refuse),
        Value::Null | Value::Bool(_) => {}
    }
}

/// Refuses a `size` that is outside `min` and `max` of `s`.
fn size(s: &Obj, min: Keyword, max: Keyword, size: usize, refuse: &mut impl FnMut(String)) {
    let limit = |key: Keyword| s.keyword(key).and_then(Value::as_u64);
    if limit(min).is_some_and(|m| (size as u64) < m) {
        refuse(format!("is shorter than `{}`", min.as_str()));
    }
    if limit(max).is_some_and(|m| (size as u64) > m) {
        refuse(format!("is longer than `{}`", max.as_str()));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The messages for `schema` in a description written as `source`, and whether its default is kept.
    fn check(schema: &Value, source: Version) -> (Vec<String>, bool) {
        let mut doc = json!({"openapi": "3.2.0", "components": {"schemas": {"S": schema}}});
        let mut diags = Diagnostics::default();
        drop_refused(&mut doc, source, &mut diags);
        let messages = diags.iter().map(|d| format!("{:?} {}", d.level, d.message)).collect();
        (messages, doc["components"]["schemas"]["S"].get("default").is_some())
    }

    /// A `default` beside a `$ref` is checked against the schema that the `$ref` refers to too.
    #[test]
    fn a_default_beside_a_ref_outside_its_target_is_not_applied() {
        let mut doc = json!({"openapi": "3.2.0", "components": {"schemas": {
            "PageSize": {"type": "integer", "enum": [10, 50]},
            "Refused": {"$ref": "#/components/schemas/PageSize", "default": 20},
            "Kept": {"$ref": "#/components/schemas/PageSize", "default": 50},
        }}});
        let mut diags = Diagnostics::default();
        drop_refused(&mut doc, Version::V32, &mut diags);
        let messages: Vec<String> = diags.iter().map(|d| format!("{} {}", d.pointer, d.message)).collect();
        assert_eq!(
            messages,
            [
                "/components/schemas/Refused/default the default `20` is not applied: it is not one of the `enum` values. \
              Change the default or the schema"
            ]
        );
        let schemas = &doc["components"]["schemas"];
        assert_eq!((schemas["Refused"].get("default"), schemas["Kept"].get("default")), (None, Some(&json!(50))));
    }

    /// JSON Schema only recommends a valid default: one that its keywords refuse is left out with a warning.
    #[test]
    fn a_default_outside_its_schema_is_not_applied() {
        let refused = [
            (
                json!({"type": "integer", "maximum": 100, "default": 500}),
                "the default `500` is not applied: it is above `maximum`",
            ),
            (
                json!({"type": "integer", "exclusiveMinimum": 1, "default": 1}),
                "the default `1` is not applied: it is below `exclusiveMinimum`",
            ),
            (
                json!({"type": "string", "maxLength": 3, "default": "four"}),
                "the default `\"four\"` is not applied: it is longer than `maxLength`",
            ),
            (
                json!({"type": "array", "minItems": 2, "default": [1]}),
                "the default `[1]` is not applied: it is shorter than `minItems`",
            ),
            (
                json!({"type": "string", "enum": ["a", "b"], "default": "c"}),
                "the default `\"c\"` is not applied: it is not one of the `enum` values",
            ),
            (
                json!({"const": "x", "default": "y"}),
                "the default `\"y\"` is not applied: it is not the `const` `\"x\"`",
            ),
        ];
        for (schema, message) in refused {
            assert_eq!(
                check(&schema, Version::V30),
                (vec![format!("Warning {message}. Change the default or the schema")], false),
                "{schema}"
            );
        }
        for schema in [
            json!({"type": "number", "enum": [1, 2], "default": 1.0}),
            json!({"const": 1, "default": 1.0}),
            json!({"type": "integer", "minimum": 1, "maximum": 100, "default": 100}),
            json!({"type": "string", "maxLength": 4, "default": "four"}),
            json!({"type": "string", "maximum": 3, "default": "any"}),
        ] {
            assert_eq!(check(&schema, Version::V32), (vec![], true), "{schema}");
        }
    }

    /// Integers compare exactly: two that are the same `f64` (`u64::MAX` and the one below) are not one value.
    #[test]
    fn a_large_integer_default_is_compared_exactly() {
        let schema = json!({"type": "integer", "format": "uint64", "const": u64::MAX, "default": u64::MAX - 1});
        let message = format!(
            "Warning the default `{}` is not applied: it is not the `const` `{}`. Change the default or the schema",
            u64::MAX - 1,
            u64::MAX
        );
        assert_eq!(check(&schema, Version::V32), (vec![message], false));
    }

    /// Before 3.1 a default MUST conform to the `type` of its schema. From 3.1 JSON Schema places no restriction on it.
    #[test]
    fn a_default_of_another_type_is_an_error_only_before_3_1() {
        let schema = json!({"type": "integer", "default": "Primary"});
        let error =
            "Error `default` is `\"Primary\"`, which `type: integer` does not allow: change the value or the type";
        for source in [Version::V20, Version::V30] {
            assert_eq!(check(&schema, source).0, [error], "{source:?}");
        }
        let warning = "Warning the default `\"Primary\"` is not applied: its `type` does not allow it. Change the \
                       default or the `type`";
        for source in [Version::V31, Version::V32] {
            assert_eq!(check(&schema, source), (vec![warning.to_owned()], false), "{source:?}");
        }
    }

    /// Numbers that an `f64` does not tell apart, ones on each side of `i64`, and any other.
    fn number() -> impl proptest::strategy::Strategy<Value = serde_json::Number> {
        use proptest::prelude::*;
        let close = [
            json!(u64::MAX),
            json!(u64::MAX - 1),
            json!(i64::MAX),
            json!(i64::MAX.unsigned_abs() + 1),
            json!(9_007_199_254_740_993_i64),
            json!(9_007_199_254_740_992.0),
            json!(1.844_674_407_370_955_2e19),
            json!(1),
            json!(1.0),
            json!(0.5),
            json!(-1),
            json!(0),
        ]
        .map(|v| v.as_number().cloned().unwrap_or_else(|| serde_json::Number::from(0)));
        prop_oneof![
            proptest::sample::select(close.to_vec()),
            any::<i64>().prop_map(serde_json::Number::from),
            any::<u64>().prop_map(serde_json::Number::from),
            any::<f64>().prop_filter_map("finite", serde_json::Number::from_f64),
        ]
    }

    proptest::proptest! {
        /// The generator keeps a default exactly when the range check or the equality of the runtime accepts it.
        #[test]
        fn a_default_is_in_range_as_the_runtime_decides(
            default in number(),
            bound in number(),
            key in proptest::sample::select(&["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "const"][..]),
        ) {
            let (_, kept) = check(&json!({"type": "number", key: bound, "default": default}), Version::V32);
            if key == "const" {
                proptest::prop_assert_eq!(kept, json_equal(&json!(bound), &json!(default)));
                return Ok(());
            }
            let bound = bound.to_string();
            let at = Some(bound.as_str());
            let bounds = match key {
                "minimum" => honig::__private::Bounds { min: at, max: None, exclusive_min: None, exclusive_max: None },
                "maximum" => honig::__private::Bounds { min: None, max: at, exclusive_min: None, exclusive_max: None },
                "exclusiveMinimum" => {
                    honig::__private::Bounds { min: None, max: None, exclusive_min: at, exclusive_max: None }
                }
                _ => honig::__private::Bounds { min: None, max: None, exclusive_min: None, exclusive_max: at },
            };
            let mut refused = vec![];
            let root = honig::__private::InstanceLocation::Root;
            honig::__private::check_decimal_range(&mut refused, &root, &default.to_string(), bounds);
            proptest::prop_assert_eq!(kept, refused.is_empty(), "{} against {}", default, bound);
        }
    }
}
