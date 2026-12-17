//! A schema whose types contradict: `allOf: [{type: string}, {type: integer}]`, or an object that requires a property
//! to which the members of its `allOf` give types with none in common. No value meets it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::json::{Doc, Fields, Keyword, Pointer, array, join};
use crate::walk::{self, Obj, Visit};

/// The types that a schema allows. `None` allows any.
type Types = Option<BTreeSet<String>>;

/// Returns (pointer, message) for each schema of `root` whose types contradict, at the place where they first do: a
/// schema that only refers to such a schema is not reported again.
pub(super) fn found(root: &Value) -> Vec<(Pointer, String)> {
    let mut found =
        Found { doc: Doc::new(root.clone()), out: vec![], types: RefCell::default(), properties: RefCell::default() };
    walk::walk(&mut root.clone(), &mut found);
    found.out
}

struct Found {
    doc: Doc,
    out: Vec<(Pointer, String)>,
    /// The types that each `$ref` met allows: a schema that many others refer to is read once.
    types: RefCell<BTreeMap<String, Types>>,
    /// The properties of each `$ref` met, as [`Found::properties`] returns them.
    properties: RefCell<BTreeMap<String, Properties>>,
}

/// The types that a schema allows for each of its properties, and the properties that it requires.
type Properties = (BTreeMap<String, Types>, BTreeSet<String>);

impl Visit for Found {
    fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
        let s: &Obj = s;
        // One source of types alone never contradicts itself.
        let keys =
            [Keyword::Type, Keyword::Ref, Keyword::AnyOf, Keyword::OneOf].into_iter().filter(|k| s.has(*k)).count();
        let sources = keys + array(s, Keyword::AllOf).count();
        if sources < 2 {
            return;
        }
        let parts = self.parts(s, &mut vec![]);
        if parts.iter().all(|p| p.as_ref().is_none_or(|t| !t.is_empty()))
            && meet_all(parts).is_some_and(|t| t.is_empty())
        {
            self.out.push((
                ptr.to_owned(),
                "its `type`, `$ref`, `allOf` members and union branches allow no type in common: no value meets it"
                    .to_owned(),
            ));
        }
        if !s.has(Keyword::AllOf) {
            return;
        }
        let (properties, required) = self.properties(s, &mut vec![], true);
        let mut members = vec![self.properties(s, &mut vec![], false).0];
        members.extend(array(s, Keyword::AllOf).map(|m| self.properties_of(m, &mut vec![]).0));
        for name in required {
            let empty = |props: &BTreeMap<String, Types>| {
                props.get(&name).is_some_and(|t| t.as_ref().is_some_and(BTreeSet::is_empty))
            };
            if empty(&properties) && !members.iter().any(empty) {
                self.out.push((
                    join(ptr, Keyword::AllOf.as_str()),
                    format!("the required property `{name}` gets types with none in common from the members of `allOf`: no value meets it"),
                ));
            }
        }
    }
}

impl Found {
    /// Returns the types that `s` allows, through `$ref`s, `allOf` members and the branches of `anyOf` and `oneOf`.
    /// `seen` contains the `$ref`s on the way: one met again is a cycle, which allows any.
    fn types(&self, s: &Value, seen: &mut Vec<String>) -> Types {
        meet_all(self.parts(s.as_object()?, seen))
    }

    /// Returns the types that each part of `o` allows: its own `type`, its `$ref`, each `allOf` member and each union.
    fn parts(&self, o: &Obj, seen: &mut Vec<String>) -> Vec<Types> {
        let mut parts = vec![own(o)];
        if let Some(r) = unseen(o, seen) {
            let cached = self.types.borrow().get(r).cloned();
            parts.push(cached.unwrap_or_else(|| {
                seen.push(r.to_owned());
                let types = self.doc.get(r).and_then(|t| self.types(t, seen));
                seen.pop();
                self.types.borrow_mut().insert(r.to_owned(), types.clone());
                types
            }));
        }
        parts.extend(array(o, Keyword::AllOf).map(|m| self.types(m, seen)));
        for key in [Keyword::AnyOf, Keyword::OneOf] {
            if let Some(branches) = o.keyword(key).and_then(Value::as_array) {
                parts.push(branches.iter().try_fold(BTreeSet::new(), |mut all, b| {
                    all.extend(self.types(b, seen)?);
                    Some(all)
                }));
            }
        }
        parts
    }

    /// [`Found::properties`] of a schema that may be no object, with its `allOf` members.
    fn properties_of(&self, s: &Value, seen: &mut Vec<String>) -> Properties {
        s.as_object().map(|o| self.properties(o, seen, true)).unwrap_or_default()
    }

    /// Returns the types that `o` allows for each of its properties, through `$ref`s and, when `members`, `allOf`
    /// members, and the properties that it requires.
    fn properties(&self, o: &Obj, seen: &mut Vec<String>, members: bool) -> Properties {
        let mut properties: BTreeMap<String, Types> = BTreeMap::new();
        let mut required: BTreeSet<String> =
            array(o, Keyword::Required).filter_map(Value::as_str).map(String::from).collect();
        let mut add = |found: Properties| {
            for (name, types) in found.0 {
                let before = properties.remove(&name).flatten();
                properties.insert(name, meet(before, types));
            }
            required.extend(found.1);
        };
        for (name, p) in o.keyword(Keyword::Properties).and_then(Value::as_object).into_iter().flatten() {
            add((BTreeMap::from([(name.clone(), self.types(p, &mut vec![]))]), BTreeSet::new()));
        }
        if let Some(r) = unseen(o, seen) {
            let cached = self.properties.borrow().get(r).cloned();
            add(cached.unwrap_or_else(|| {
                seen.push(r.to_owned());
                let found = self.doc.get(r).map(|t| self.properties_of(t, seen)).unwrap_or_default();
                seen.pop();
                self.properties.borrow_mut().insert(r.to_owned(), found.clone());
                found
            }));
        }
        if members {
            for m in array(o, Keyword::AllOf) {
                add(self.properties_of(m, seen));
            }
        }
        (properties, required)
    }
}

/// Returns the `$ref` of `o` unless `seen` contains it: one met again is a cycle.
fn unseen<'v>(o: &'v Obj, seen: &[String]) -> Option<&'v str> {
    o.keyword(Keyword::Ref).and_then(Value::as_str).filter(|r| !seen.iter().any(|s| s == r))
}

/// Returns the types that the `type` of `o` lists, with `null` when it is `nullable`.
fn own(o: &Obj) -> Types {
    let mut types: BTreeSet<String> = match o.keyword(Keyword::Type)? {
        Value::String(t) => BTreeSet::from([t.clone()]),
        Value::Array(listed) => listed.iter().filter_map(Value::as_str).map(String::from).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => return None,
    };
    if o.keyword(Keyword::Nullable) == Some(&Value::Bool(true)) {
        types.insert("null".to_owned());
    }
    Some(types)
}

/// Returns the types that every one of `parts` allows.
fn meet_all(parts: Vec<Types>) -> Types {
    parts.into_iter().fold(None, meet)
}

/// Returns the types that both `a` and `b` allow. An `integer` is a `number`.
fn meet(a: Types, b: Types) -> Types {
    let (Some(a), Some(b)) = (&a, &b) else { return a.or(b) };
    let integer = |x: &BTreeSet<String>, y: &BTreeSet<String>| x.contains("integer") && y.contains("number");
    let mut both: BTreeSet<String> = a.intersection(b).cloned().collect();
    if integer(a, b) || integer(b, a) {
        both.insert("integer".to_owned());
    }
    Some(both)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn found_in(schemas: &Value) -> Vec<String> {
        found(&json!({"openapi": "3.2.0", "components": {"schemas": schemas}}))
            .into_iter()
            .map(|(ptr, _)| ptr.to_string())
            .collect()
    }

    /// Three sources of types that share none are reported too.
    #[test]
    fn three_sources_with_none_in_common_are_reported() {
        let clash = json!({"allOf": [{"type": "string"}, {"type": "integer"}, {"type": "boolean"}]});
        assert_eq!(found_in(&json!({"Sku": clash})), ["/components/schemas/Sku"]);
    }

    /// Types with none in common are reported where they meet, and not again at a schema that refers there.
    #[test]
    fn types_with_none_in_common_are_reported_once() {
        let clash = json!({"allOf": [{"type": "string"}, {"type": "integer"}]});
        assert_eq!(
            found_in(&json!({"Sku": clash, "Line": {"$ref": "#/components/schemas/Sku"}})),
            ["/components/schemas/Sku"]
        );
        assert_eq!(
            found_in(&json!({"Qty": {"allOf": [{"type": "number"}, {"type": "integer"}]}})),
            Vec::<String>::new()
        );
        let union = json!({"type": "array", "anyOf": [{"type": "object"}, {"type": ["string", "null"]}]});
        assert_eq!(found_in(&json!({"Tags": union})), ["/components/schemas/Tags"]);
        assert_eq!(
            found_in(&json!({"Tags": {"type": "array", "anyOf": [{"type": "array"}, {}]}})),
            Vec::<String>::new()
        );
    }

    /// A required property to which the members of `allOf` give types with none in common, through `$ref`s, leaves no
    /// value. An optional one leaves the values without it.
    #[test]
    fn a_required_property_whose_members_clash_is_reported() {
        let schemas = |required: Value| {
            json!({
                "Envelope": {"type": "object", "required": required, "properties": {"result": {"anyOf": [{"type": "object"}, {"type": "array"}]}}},
                "Single": {"allOf": [{"$ref": "#/components/schemas/Envelope"}, {"properties": {"result": {"type": "object", "nullable": true}}}]},
                "Products": {"allOf": [{"$ref": "#/components/schemas/Single"}, {"properties": {"result": {"type": "array"}}}]},
                "Page": {"allOf": [{"$ref": "#/components/schemas/Products"}, {"properties": {"page": {"type": "integer"}}}]}
            })
        };
        assert_eq!(found_in(&schemas(json!(["result"]))), ["/components/schemas/Products/allOf"]);
        assert_eq!(found_in(&schemas(json!([]))), Vec::<String>::new());
    }
}
