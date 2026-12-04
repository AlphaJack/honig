//! A `default` that its own schema refuses: `{maximum: 100, default: 500}`. JSON Schema 2020-12 places no restriction
//! on it and only recommends that it be valid. A field that the sender leaves out would hold a value that no sender
//! could have written, so the default is not applied. Before 3.1 a `default` MUST conform to the `type` of its schema:
//! one of another type is an error there.

use honig::__private::json_equal;
use serde_json::Value;

use crate::diag::Diagnostics;
use crate::version::Version;
use crate::walk::{Obj, Visit};

/// Leaves out each `default` of `doc` that its schema refuses, with a warning at its pointer. `source` is the version
/// that the description was written in: before 3.1 a `default` of another `type` is an error.
pub(crate) fn drop_refused(doc: &mut Value, source: Version, diags: &mut Diagnostics) {
    struct Defaults<'a> {
        source: Version,
        diags: &'a mut Diagnostics,
    }
    impl Visit for Defaults<'_> {
        fn schema(&mut self, s: &mut Obj, ptr: &str) {
            let Some(default) = s.get("default") else { return };
            let at = crate::json::join(ptr, "default");
            if let Some(why) = super::enum_type::type_refuses(s, "default", default) {
                if matches!(self.source, Version::V20 | Version::V30) {
                    self.diags.error(at, why);
                    return;
                }
                self.diags.warning(at, format!("the default `{default}` is not applied: its `type` does not allow it"));
                s.remove("default");
                return;
            }
            let mut whys = vec![];
            refusals(s, default, &mut |why| whys.push(why));
            if !whys.is_empty() {
                self.diags.warning(at, format!("the default `{default}` is not applied: it {}", whys.join(" and ")));
                s.remove("default");
            }
        }
    }
    crate::walk::walk(doc, &mut Defaults { source, diags });
}

/// Calls `refuse` with why each keyword of `s` beside `type` refuses `default`.
fn refusals(s: &Obj, default: &Value, refuse: &mut impl FnMut(String)) {
    if let Some(Value::Array(values)) = s.get("enum")
        && !values.iter().any(|value| json_equal(value, default))
    {
        refuse("is not one of the `enum` values".to_owned());
    }
    if let Some(constant) = s.get("const")
        && !json_equal(constant, default)
    {
        refuse(format!("is not the `const` `{constant}`"));
    }
    let bound = |key: &str| s.get(key).and_then(Value::as_number);
    match default {
        Value::Number(n) => {
            let below = |key: &str, exclusive: bool| {
                bound(key).is_some_and(|b| {
                    super::unsatisfiable::less(n, b) || (exclusive && !super::unsatisfiable::less(b, n))
                })
            };
            let above = |key: &str, exclusive: bool| {
                bound(key).is_some_and(|b| {
                    super::unsatisfiable::less(b, n) || (exclusive && !super::unsatisfiable::less(n, b))
                })
            };
            for (key, exclusive) in [("minimum", false), ("exclusiveMinimum", true)] {
                if below(key, exclusive) {
                    refuse(format!("is below `{key}`"));
                }
            }
            for (key, exclusive) in [("maximum", false), ("exclusiveMaximum", true)] {
                if above(key, exclusive) {
                    refuse(format!("is above `{key}`"));
                }
            }
        }
        Value::String(text) => size(s, "minLength", "maxLength", text.chars().count(), refuse),
        Value::Array(items) => size(s, "minItems", "maxItems", items.len(), refuse),
        Value::Object(members) => size(s, "minProperties", "maxProperties", members.len(), refuse),
        Value::Null | Value::Bool(_) => {}
    }
}

/// Refuses a `size` that is outside `min` and `max` of `s`.
fn size(s: &Obj, min: &str, max: &str, size: usize, refuse: &mut impl FnMut(String)) {
    let limit = |key: &str| s.get(key).and_then(Value::as_u64);
    if limit(min).is_some_and(|m| (size as u64) < m) {
        refuse(format!("is shorter than `{min}`"));
    }
    if limit(max).is_some_and(|m| (size as u64) > m) {
        refuse(format!("is longer than `{max}`"));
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
            assert_eq!(check(&schema, Version::V30), (vec![format!("Warning {message}")], false), "{schema}");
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
        let message =
            format!("Warning the default `{}` is not applied: it is not the `const` `{}`", u64::MAX - 1, u64::MAX);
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
        let warning = "Warning the default `\"Primary\"` is not applied: its `type` does not allow it";
        for source in [Version::V31, Version::V32] {
            assert_eq!(check(&schema, source), (vec![warning.to_owned()], false), "{source:?}");
        }
    }
}
