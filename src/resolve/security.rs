//! The Security Requirements of a description: where they are and which keys match no Security Scheme.

use serde_json::Value;

use crate::json::{Fields, Member, Pointer, join};

/// Returns the Security Requirement keys that match no `components.securitySchemes` entry
/// (after bundling) as (pointer of the requirement object, key).
pub(crate) fn unresolved_security(root: &Value) -> Vec<(Pointer, String)> {
    let mut keys = vec![];
    security_keys(root, &mut keys);
    let schemes = root.pointer("/components/securitySchemes").and_then(Value::as_object);
    // A plain name that no entry has is an error of validation already.
    keys.retain(|(_, k)| match schemes.and_then(|m| m.get(k)) {
        Some(s) => !is_scheme(root, s),
        None => k.contains('#'),
    });
    keys
}

/// Is `s`, through local `$ref`s, a Security Scheme of a known `type`?
fn is_scheme<'a>(root: &'a Value, mut s: &'a Value) -> bool {
    const TYPES: &[&str] = &["apiKey", "http", "oauth2", "openIdConnect", "mutualTLS"];
    let mut seen = vec![];
    while let Some(r) = s.keyword(Member::Ref).and_then(Value::as_str) {
        let Some(next) = r.strip_prefix('#').and_then(|p| root.pointer(p)) else { return false };
        if seen.contains(&r) {
            return false;
        }
        seen.push(r);
        s = next;
    }
    s.keyword(Member::Type).and_then(Value::as_str).is_some_and(|t| TYPES.contains(&t))
}

/// Visits every Security Requirement key as (pointer of its requirement object, key).
pub(super) fn security_keys(root: &Value, out: &mut Vec<(Pointer, String)>) {
    for (ptr, v) in security_values(root) {
        for (i, r) in v.as_array().into_iter().flatten().enumerate() {
            for k in r.as_object().into_iter().flat_map(|r| r.keys()) {
                out.push((join(&ptr, &i.to_string()), k.clone()));
            }
        }
    }
}

/// Returns the pointer of every `security` that is not a list. A `null` (a bare `security:` in YAML) would read as
/// absent, so the operation would not get the root requirement.
pub(crate) fn security_not_lists(root: &Value) -> Vec<Pointer> {
    security_values(root).into_iter().filter(|(_, v)| !v.is_array()).map(|(p, _)| p).collect()
}

/// Returns every `security` as (its pointer, its value). They sit at the root and on operations. The walk follows the
/// structure: the path items of `paths`, `webhooks`, `components.pathItems` and `components.callbacks`, and the
/// callbacks of each operation. A name that the description chose (a path item called `default`, `example` or `schema`)
/// is not a keyword.
fn security_values(root: &Value) -> Vec<(Pointer, &Value)> {
    let mut out = vec![];
    if let Some(security) = root.keyword(Member::Security) {
        out.push((Pointer::from_escaped("/security"), security));
    }
    for key in [Member::Paths, Member::Webhooks] {
        path_items(root.keyword(key), &join(&Pointer::root(), key.as_str()), &mut out);
    }
    let components = root.keyword(Member::Components);
    path_items(
        components.and_then(|c| c.keyword(Member::PathItems)),
        &Pointer::from_escaped("/components/pathItems"),
        &mut out,
    );
    callbacks(
        components.and_then(|c| c.keyword(Member::Callbacks)),
        &Pointer::from_escaped("/components/callbacks"),
        &mut out,
    );
    out
}

/// Visits the path items of a map of them at `ptr`.
fn path_items<'a>(map: Option<&'a Value>, ptr: &Pointer, out: &mut Vec<(Pointer, &'a Value)>) {
    use crate::spec::METHODS;
    for (name, item) in map.and_then(Value::as_object).into_iter().flatten() {
        let item_ptr = join(ptr, name);
        let extra = item.keyword(Member::AdditionalOperations).and_then(Value::as_object).into_iter().flatten();
        let extra = extra.map(|(m, op)| (join(&join(&item_ptr, Member::AdditionalOperations.as_str()), m), op));
        let methods = METHODS.iter().filter_map(|m| item.get(m).map(|op| (join(&item_ptr, m), op)));
        for (op_ptr, op) in methods.chain(extra) {
            if let Some(security) = op.keyword(Member::Security) {
                out.push((join(&op_ptr, Member::Security.as_str()), security));
            }
            callbacks(op.keyword(Member::Callbacks), &join(&op_ptr, Member::Callbacks.as_str()), out);
        }
    }
}

/// Visits the callbacks of a map of them at `ptr`: each is a map of expressions to path items.
fn callbacks<'a>(map: Option<&'a Value>, ptr: &Pointer, out: &mut Vec<(Pointer, &'a Value)>) {
    for (name, callback) in map.and_then(Value::as_object).into_iter().flatten() {
        path_items(Some(callback), &join(ptr, name), out);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::unresolved_security;

    /// Entries of `names` that are no Security Scheme: each requirement on one is unresolved.
    fn broken(names: &[&str]) -> Value {
        names.iter().map(|n| ((*n).to_owned(), json!({"type": "unknown"}))).collect::<Map<_, _>>().into()
    }

    #[test]
    fn a_name_that_is_a_keyword_still_holds_requirements() {
        let op = |key: &str| json!({"get": {"security": [{key: []}], "responses": {}}});
        let root = json!({
            "openapi": "3.2.0",
            "webhooks": {"default": op("hook")},
            "paths": {"/a": {"get": {"responses": {}, "callbacks": {"example": {"{$url}": op("callback")}}}}},
            "components": {"pathItems": {"schema": op("item")}, "callbacks": {"enum": {"{$url}": op("shared")}},
                "securitySchemes": broken(&["callback", "hook", "item", "shared"])}
        });
        let mut keys: Vec<String> = unresolved_security(&root).into_iter().map(|(_, k)| k).collect();
        keys.sort();
        assert_eq!(keys, ["callback", "hook", "item", "shared"]);
    }

    #[test]
    fn security_requirements_are_found_only_where_they_apply() {
        let root = json!({
            "openapi": "3.2.0",
            "security": [{"root": []}],
            "paths": {"/a": {
                "security": [{"pathItem": []}],
                "get": {"security": [{"get": []}], "responses": {}},
                "additionalOperations": {"COPY": {"security": [{"copy": []}], "responses": {}}}
            }},
            "components": {"schemas": {"S": {"properties": {"security": {"example": {"security": [{"data": []}]}}}}},
                "securitySchemes": broken(&["root", "pathItem", "get", "copy", "data"])}
        });
        let keys: Vec<String> = unresolved_security(&root).into_iter().map(|(_, k)| k).collect();
        assert_eq!(keys, ["root", "get", "copy"]);
    }
}
