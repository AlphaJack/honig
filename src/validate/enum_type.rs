//! An `enum` or `const` value that its schema's `type` does not allow. An unquoted YAML `type: string, enum: [007,
//! 1.10]` is the numbers 7 and 1.1: the type falls back to a JSON value and refuses `"007"`.

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json;
use crate::json::{Fields, Keyword, Pointer};
use crate::walk::{Obj, Visit};

/// Returns (pointer, message) for each `enum` or `const` value of `root` that its `type` does not allow.
pub(crate) fn found(root: &Value) -> Vec<(Pointer, String)> {
    crate::walk::findings(root, rule)
}

/// Leaves out each `enum` value of `doc` that its `type` does not allow, with a warning at its pointer, when another
/// value stays: such a value never validates, so the schema accepts the same values without it. An `enum` that keeps
/// no value accepts none and stays for [`found`] to refuse.
pub(crate) fn drop_refused(doc: &mut Value, diags: &mut Diagnostics) {
    struct Enums<'a>(&'a mut Diagnostics);
    impl Visit for Enums<'_> {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            let Some(Value::Array(values)) = s.keyword(Keyword::Enum) else { return };
            let refused: Vec<usize> =
                (0..values.len()).filter(|&i| type_refuses(s, Keyword::Enum, &values[i]).is_some()).collect();
            if refused.is_empty() || refused.len() == values.len() {
                return;
            }
            for &i in &refused {
                let why = type_refuses(s, Keyword::Enum, &values[i]).unwrap_or_default();
                self.0.warning(
                    json::join(&json::join(ptr, Keyword::Enum.as_str()), &i.to_string()),
                    format!("left out: {why}"),
                );
            }
            if let Some(Value::Array(values)) = s.get_mut(Keyword::Enum.as_str()) {
                let mut i = 0;
                values.retain(|_| {
                    i += 1;
                    !refused.contains(&(i - 1))
                });
            }
        }
    }
    crate::walk::walk(doc, &mut Enums(diags));
}

/// Is `v` a value of JSON Schema type `t`?
pub(super) fn is(v: &Value, t: &str) -> bool {
    match t {
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "number" => v.is_number(),
        // Any integer converts to a float without a fraction, so a whole float such as `7.0` is one too.
        "integer" => v.as_f64().is_some_and(|f| f.fract() == 0.0),
        _ => true,
    }
}

/// Returns `v` as the description wrote it where JSON can tell: a YAML `007` loads as the float `7.0` and shows as `7`.
fn shown(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if v.is_f64() && f.fract() == 0.0 => format!("{f:.0}"),
        _ => v.to_string(),
    }
}

/// Pushes each `enum` or `const` value of `s` that its `type` does not allow.
fn rule(s: &Obj, ptr: &Pointer, out: &mut Vec<(Pointer, String)>) {
    let listed = json::array(s, Keyword::Enum).map(|v| (Keyword::Enum, v));
    for (key, value) in listed.chain(s.keyword(Keyword::Const).map(|v| (Keyword::Const, v))) {
        if let Some(why) = type_refuses(s, key, value) {
            out.push((json::join(ptr, key.as_str()), why));
        }
    }
}

/// Returns why the `type` of `s` does not allow `value`, the value of its keyword `key`, with the fix. `None` when it
/// allows it or `s` has no `type`.
pub(super) fn type_refuses(s: &Obj, key: Keyword, value: &Value) -> Option<String> {
    let key = key.as_str();
    let types: Vec<&str> = match s.keyword(Keyword::Type) {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    if types.iter().any(|t| is(value, t)) {
        return None;
    }
    let allowed = if let [one] = types.as_slice() { (*one).to_owned() } else { format!("[{}]", types.join(", ")) };
    // An unquoted YAML number or boolean where the type is a string: the quotes are the fix.
    let unquoted = (value.is_number() || value.is_boolean()) && types.contains(&"string");
    let fix = if unquoted { "quote it" } else { "change the value or the type" };
    Some(format!("`{key}` is `{}`, which `type: {allowed}` does not allow: {fix}", shown(value)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An enum that its type refuses in full is left as it is. A number in a list of booleans is no missing quote.
    #[test]
    fn a_fully_refused_enum_stays_and_only_a_string_type_asks_for_quotes() {
        let run = |schema: Value| {
            let mut doc = json!({"openapi": "3.2.0", "components": {"schemas": {"Flag": schema}}});
            let mut d = Diagnostics::default();
            drop_refused(&mut doc, &mut d);
            (doc["components"]["schemas"]["Flag"]["enum"].clone(), d)
        };
        let (kept, d) = run(json!({"type": "boolean", "enum": [1, 2]}));
        assert_eq!((kept, d.iter().count()), (json!([1, 2]), 0));
        let (_, d) = run(json!({"type": "boolean", "enum": [true, 1]}));
        assert!(d.iter().any(|x| x.message.ends_with("change the value or the type")), "{d:?}");
    }

    /// Each JSON Schema type accepts its own values and none of another type: `7.0` is an integer, `7.5` is not.
    #[test]
    fn a_value_is_of_its_own_type_only() {
        let values = [json!("a"), json!(true), json!(null), json!({}), json!([]), json!(7.5), json!(-7), json!(7.0)];
        let types = ["string", "boolean", "null", "object", "array", "number", "integer"];
        let own = |v: &Value| match v {
            Value::String(_) => vec!["string"],
            Value::Bool(_) => vec!["boolean"],
            Value::Null => vec!["null"],
            Value::Object(_) => vec!["object"],
            Value::Array(_) => vec!["array"],
            Value::Number(n) if n.as_f64().is_some_and(|f| f.fract() == 0.0) => vec!["number", "integer"],
            Value::Number(_) => vec!["number"],
        };
        for v in &values {
            for t in types {
                assert_eq!(is(v, t), own(v).contains(&t), "{v} as {t}");
            }
        }
        assert!(is(&json!(u64::MAX), "integer"));
    }

    fn count(schema: &Value) -> usize {
        found(&json!({"openapi": "3.2.0", "components": {"schemas": {"S": schema}}})).len()
    }

    /// The message names the keyword and the type, and says "quote it" only where quotes are the fix.
    #[test]
    fn a_value_outside_the_type_names_its_keyword_and_the_fix() {
        let messages = |schema: Value| -> Vec<String> {
            let doc = json!({"openapi": "3.2.0", "components": {"schemas": {"S": schema}}});
            found(&doc).into_iter().map(|(_, m)| m).collect()
        };
        assert_eq!(
            messages(json!({"type": ["integer", "null"], "const": "gg"})),
            ["`const` is `\"gg\"`, which `type: [integer, null]` does not allow: change the value or the type"]
        );
        assert_eq!(
            messages(json!({"type": "string", "enum": [7]})),
            ["`enum` is `7`, which `type: string` does not allow: quote it"]
        );
    }

    #[test]
    fn a_value_outside_the_type_is_reported_once() {
        assert_eq!(count(&json!({"type": "string", "enum": [7, 1.1, "ok"]})), 2);
        assert_eq!(count(&json!({"type": "integer", "const": "7"})), 1);
        assert_eq!(count(&json!({"type": ["string", "null"], "enum": ["a", null]})), 0);
        assert_eq!(count(&json!({"type": "integer", "enum": [1, 2.0]})), 0, "2.0 is an integer");
        assert_eq!(count(&json!({"enum": [7, "a"]})), 0, "no type, nothing to contradict");
    }

    /// A YAML `007` loads as the float `7.0`: the message shows `7`, as the description wrote the number.
    #[test]
    fn a_whole_float_shows_as_an_integer() {
        let found = found(
            &json!({"openapi": "3.2.0", "components": {"schemas": {"S": {"type": "string", "enum": [7.0, 1.5]}}}}),
        );
        let shown: Vec<&str> = found.iter().map(|(_, m)| m.split('`').nth(3).unwrap_or_default()).collect();
        assert_eq!(shown, ["7", "1.5"]);
    }
}
