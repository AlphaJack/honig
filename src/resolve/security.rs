//! The Security Requirements of a description: where they are and which keys match no Security Scheme.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::json::{Doc, Fields, Member, Pointer, join, pointer};
use crate::spec::METHODS;

/// Returns the Security Requirement keys that match no `components.securitySchemes` entry
/// (after bundling) as (pointer of the requirement object, key).
pub(crate) fn unresolved_security(doc: &Doc) -> Vec<(Pointer, String)> {
    let root = &doc.root;
    let mut keys = security_keys(doc);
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

/// Returns every Security Requirement key as (pointer of its requirement object, key).
pub(super) fn security_keys(doc: &Doc) -> Vec<(Pointer, String)> {
    let mut out = vec![];
    for (ptr, v) in security_values(doc) {
        for (i, r) in v.as_array().into_iter().flatten().enumerate() {
            for k in r.as_object().into_iter().flat_map(|r| r.keys()) {
                out.push((join(&ptr, &i.to_string()), k.clone()));
            }
        }
    }
    out
}

/// Returns the pointer of every `security` that is not a list. A `null` (a bare `security:` in YAML) would read as
/// absent, so the operation would not get the root requirement.
pub(crate) fn security_not_lists(doc: &Doc) -> Vec<Pointer> {
    security_values(doc).into_iter().filter(|(_, v)| !v.is_array()).map(|(p, _)| p).collect()
}

/// Returns every `security` as (its pointer, its value): the root's and that of each of [`operations`].
fn security_values(doc: &Doc) -> Vec<(Pointer, &Value)> {
    let security = |ptr: Pointer| {
        let at = join(&ptr, Member::Security.as_str());
        pointer(&doc.root, &at).map(|security| (at, security))
    };
    std::iter::once(Pointer::root()).chain(operations(doc)).filter_map(security).collect()
}

/// Returns the pointer of every operation that the root `security` applies to. The walk follows the structure: the path
/// items of `paths`, `webhooks`, `components.pathItems` and `components.callbacks`, the callbacks of each operation,
/// and what a path item or a callback refers to by a local `$ref`, wherever that is. A name that the description chose
/// (a path item called `default`, `example` or `schema`) is not a keyword.
pub(crate) fn operations(doc: &Doc) -> Vec<Pointer> {
    let mut walk = Walk { doc, seen: BTreeSet::new(), operations: vec![] };
    for key in [Member::Paths, Member::Webhooks] {
        walk.path_items(&join(&Pointer::root(), key.as_str()));
    }
    walk.path_items(&Pointer::from_escaped("/components/pathItems"));
    walk.callbacks(&Pointer::from_escaped("/components/callbacks"));
    walk.operations
}

/// The state of [`operations`].
struct Walk<'a> {
    doc: &'a Doc,
    /// The path items and callbacks visited: a `$ref` may lead to one twice, or back to itself.
    seen: BTreeSet<Pointer>,
    operations: Vec<Pointer>,
}

impl<'a> Walk<'a> {
    /// Returns the value at `ptr` on its first visit, after the visit of what its `$ref` refers to as `visit` does.
    fn first(&mut self, ptr: &Pointer, visit: fn(&mut Self, &Pointer)) -> Option<&'a Value> {
        let doc = self.doc;
        let v = pointer(&doc.root, ptr).filter(|_| self.seen.insert(ptr.clone()))?;
        if let Some(target) = v.keyword(Member::Ref).and_then(Value::as_str).and_then(|r| doc.local_pointer(r)) {
            visit(self, &target);
        }
        Some(v)
    }

    /// Visits the path items of the map of them at `ptr`.
    fn path_items(&mut self, ptr: &Pointer) {
        let doc = self.doc;
        for name in pointer(&doc.root, ptr).and_then(Value::as_object).into_iter().flat_map(|m| m.keys()) {
            self.path_item(&join(ptr, name));
        }
    }

    fn path_item(&mut self, ptr: &Pointer) {
        let Some(item) = self.first(ptr, Self::path_item) else { return };
        let extra = item.keyword(Member::AdditionalOperations).and_then(Value::as_object).into_iter().flatten();
        let extra = extra.map(|(m, _)| join(&join(ptr, Member::AdditionalOperations.as_str()), m));
        let methods = METHODS.iter().filter_map(|m| item.get(m).map(|_| join(ptr, m)));
        for op in methods.chain(extra) {
            self.operations.push(op.clone());
            self.callbacks(&join(&op, Member::Callbacks.as_str()));
        }
    }

    /// Visits the callbacks of the map of them at `ptr`: each is a map of expressions to path items.
    fn callbacks(&mut self, ptr: &Pointer) {
        let doc = self.doc;
        for name in pointer(&doc.root, ptr).and_then(Value::as_object).into_iter().flat_map(|m| m.keys()) {
            self.callback(&join(ptr, name));
        }
    }

    fn callback(&mut self, ptr: &Pointer) {
        if self.first(ptr, Self::callback).is_some() {
            self.path_items(ptr);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::unresolved_security;
    use crate::json::Doc;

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
        let mut keys: Vec<String> = unresolved_security(&Doc::new(root)).into_iter().map(|(_, k)| k).collect();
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
        let keys: Vec<String> = unresolved_security(&Doc::new(root)).into_iter().map(|(_, k)| k).collect();
        assert_eq!(keys, ["root", "get", "copy"]);
    }

    /// An operation behind a `$ref` to a path item or a callback outside `components` is checked as any other: a
    /// requirement on a scheme that is not defined stops generation, whichever version the description is written in.
    #[test]
    fn a_requirement_behind_a_ref_is_checked() {
        let op = json!({"security": [{"missing": []}], "responses": {"204": {"description": "ok"}}});
        let item = json!({"get": op});
        let by_callback = json!({"get": {"responses": {"204": {"description": "ok"}},
            "callbacks": {"counted": {"$ref": "#/x-callbacks/counted"}}}});
        let info = json!({"title": "Stock", "version": "1"});
        let by_item = json!({"/stock": {"$ref": "#/x-items/stock"}});
        let docs = [
            json!({"openapi": "3.2.0", "info": info, "paths": by_item, "x-items": {"stock": item}}),
            json!({"openapi": "3.0.3", "info": info, "paths": by_item, "x-items": {"stock": item}}),
            json!({"swagger": "2.0", "info": info, "paths": by_item, "x-items": {"stock": item}}),
            json!({"openapi": "3.2.0", "info": info, "paths": {"/stock": by_callback},
                "x-callbacks": {"counted": {"{$request.body#/url}": item}}}),
        ];
        for doc in docs {
            let Err(diags) = crate::tests::common::generate(&doc, &[], &crate::emit::Options::default()) else {
                panic!("generated a server that skips the requirement: {doc:#}")
            };
            let errors: Vec<&str> = diags.iter().map(|d| d.message.as_str()).collect();
            assert!(errors.contains(&"security scheme `missing` is not defined"), "{errors:?}");
        }
    }

    /// A `security` behind a `$ref` to a path item outside `components` is found, once.
    #[test]
    fn security_requirements_are_found_behind_a_ref() {
        let root = json!({
            "openapi": "3.2.0",
            "paths": {"/a": {"$ref": "#/x-items/a"}, "/b": {"$ref": "#/x-items/a"}},
            "x-items": {"a": {"$ref": "#/x-items/a", "get": {"security": [{"item": []}], "responses": {}}}},
            "components": {"securitySchemes": broken(&["item"])}
        });
        let keys: Vec<String> = unresolved_security(&Doc::new(root)).into_iter().map(|(_, k)| k).collect();
        assert_eq!(keys, ["item"]);
    }
}
