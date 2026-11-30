//! An `enum`, `const` or `default` value that its schema's `type` does not allow. An unquoted YAML `type: string, enum: [007,
//! 1.10]` is the numbers 7 and 1.1: the type falls back to a JSON value and refuses `"007"`.

use serde_json::Value;

use crate::walk::Obj;

/// Returns (pointer, message) for each `enum` or `const` value of `root` that its `type` does not allow.
pub(crate) fn found(root: &Value) -> Vec<(String, String)> {
    crate::walk::findings(root, rule)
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
fn rule(s: &Obj, ptr: &str, out: &mut Vec<(String, String)>) {
    let types: Vec<&str> = match s.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        _ => return,
    };
    let one_of = |v: &Value| types.iter().any(|t| is(v, t));
    let listed = s.get("enum").and_then(Value::as_array).into_iter().flatten().map(|v| ("enum", v));
    let single = ["const", "default"].into_iter().filter_map(|key| s.get(key).map(|v| (key, v)));
    for (key, value) in listed.chain(single) {
        if !one_of(value) {
            let at = crate::json::join(ptr, key);
            let allowed =
                if let [one] = types.as_slice() { (*one).to_owned() } else { format!("[{}]", types.join(", ")) };
            // An unquoted YAML number or boolean where the type is a string: the quotes are the fix.
            let unquoted = (value.is_number() || value.is_boolean()) && types.contains(&"string");
            let fix = if unquoted { "quote it" } else { "change the value or the type" };
            out.push((at, format!("`{key}` is `{}`, which `type: {allowed}` does not allow: {fix}", shown(value))));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
            messages(json!({"type": ["integer", "null"], "default": "gg"})),
            ["`default` is `\"gg\"`, which `type: [integer, null]` does not allow: change the value or the type"]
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
