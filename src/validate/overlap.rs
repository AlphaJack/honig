//! Union branches that one value can match. An `anyOf` decodes such a value as the branch that keeps the most of its
//! members. When neither of two branches declares all that the other does, a tie drops what only one declares: a
//! warning says so. A `oneOf` without a discriminator refuses such a value: a warning says so too.
//!
//! A discriminated `oneOf` whose branches can all match one value. 3.2 says a discriminator "MUST NOT change the
//! validation outcome": `oneOf` still means exactly one. Branches `Candle` and `Jar` that share every property both
//! match `{"kind": "candle", "name": "Linden"}`, and the value is invalid. A branch that sets the discriminating property
//! with `const` (or a one-value `enum`) cannot match another branch's tag. A warning lists the branches that do not.
//!
//! Two branches of a `oneOf` that are the same schema, but for annotations, refuse every value of that schema: each such
//! value matches both. A warning says so. When every branch has such a twin, the `oneOf` refuses every value: an error.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json::{Doc, join};
use crate::walk::{self, Obj, Visit};

/// Warns about each discriminated `oneOf` with a branch that does not pin its tag, and about each union with two
/// object branches that nothing tells apart. Reports each `oneOf` whose every branch has a twin.
pub(crate) fn check(doc: &Doc, diags: &mut Diagnostics) {
    let mut found = Found { doc, out: vec![], errors: vec![] };
    walk::walk(&mut doc.root.clone(), &mut found);
    for (ptr, message) in found.out {
        diags.warning(&ptr, message);
    }
    for (ptr, message) in found.errors {
        diags.error(&ptr, message);
    }
}

/// Are the branches of an `anyOf` all objects, two of which one value can match while neither declares what the other
/// does? Such an `anyOf` decodes every branch that matches: a struct of one `Option` per branch.
pub(crate) fn ties(doc: &Doc, branches: &[Value]) -> bool {
    let found = Found { doc, out: vec![], errors: vec![] };
    let Some(objects) = branches.iter().map(|b| found.object(b, &mut vec![])).collect::<Option<Vec<_>>>() else {
        return false;
    };
    objects.iter().enumerate().any(|(i, x)| objects[i + 1..].iter().any(|y| !(x.apart(y) || x.keeps(y) || y.keeps(x))))
}

/// Keywords that never change which values a schema accepts.
const ANNOTATIONS: [&str; 8] =
    ["title", "description", "summary", "examples", "example", "deprecated", "$comment", "externalDocs"];

struct Found<'a> {
    doc: &'a Doc,
    out: Vec<(String, String)>,
    errors: Vec<(String, String)>,
}

/// What tells an object branch apart: its properties, the required ones and the `const` or `enum` and `type` of each. Being closed
/// does not: a closed branch still accepts a value of the properties that both declare.
#[derive(Default)]
struct Object {
    properties: BTreeSet<String>,
    required: BTreeSet<String>,
    values: BTreeMap<String, Vec<Value>>,
    types: BTreeMap<String, Value>,
    schemas: BTreeMap<String, Value>,
}

impl Object {
    /// Can no value match both `self` and `other`? A required property of one that the other does not declare or
    /// types otherwise, or a property whose `const` or `enum` values the other never allows, tells them apart.
    fn apart(&self, other: &Self) -> bool {
        let missing = |a: &Self, b: &Self| {
            a.required.iter().any(|r| {
                !b.properties.contains(r) || a.types.get(r).is_some_and(|t| b.types.get(r).is_some_and(|u| u != t))
            })
        };
        let values =
            self.values.iter().any(|(k, v)| other.values.get(k).is_some_and(|w| !v.iter().any(|x| w.contains(x))));
        missing(self, other) || missing(other, self) || values
    }

    /// Does `self` declare every property of `other`, each with the same schema? Then a value of both decodes as `self`
    /// with nothing lost.
    fn keeps(&self, other: &Self) -> bool {
        other.schemas.iter().all(|(k, s)| self.schemas.get(k) == Some(s))
    }
}

impl Found<'_> {
    /// Returns the object that `branch` describes through `$ref`s and `allOf` members, or `None` for a branch that is
    /// no object or declares no property. `seen` contains the `$ref`s on the way: one met again is a cycle, which adds nothing.
    fn object(&self, branch: &Value, seen: &mut Vec<String>) -> Option<Object> {
        if let Some(r) = branch.get("$ref").and_then(Value::as_str) {
            if seen.iter().any(|s| s == r) {
                return Some(Object::default());
            }
            seen.push(r.to_owned());
            let found = self.doc.get(r).and_then(|t| self.object(t, seen));
            seen.pop();
            return found;
        }
        let typed = branch.get("type").and_then(Value::as_str);
        if typed.is_some_and(|t| t != "object") || (typed.is_none() && branch.get("properties").is_none()) {
            return None;
        }
        let mut o = Object::default();
        for (name, p) in branch.get("properties").and_then(Value::as_object).into_iter().flatten() {
            o.properties.insert(name.clone());
            o.schemas.insert(name.clone(), p.clone());
            if let Some(c) = p.get("const") {
                o.values.insert(name.clone(), vec![c.clone()]);
            } else if let Some(listed) = p.get("enum").and_then(Value::as_array) {
                o.values.insert(name.clone(), listed.clone());
            }
            if let Some(t) = p.get("type") {
                o.types.insert(name.clone(), t.clone());
            }
        }
        o.required.extend(
            branch
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from),
        );
        for m in branch.get("allOf").and_then(Value::as_array).into_iter().flatten() {
            let m = self.object(m, seen).unwrap_or_default();
            o.properties.extend(m.properties);
            o.required.extend(m.required);
            o.values.extend(m.values);
            o.types.extend(m.types);
            o.schemas.extend(m.schemas);
        }
        (!o.properties.is_empty()).then_some(o)
    }

    /// Records an error for each two object branches of an `anyOf`, or of a `oneOf` without a discriminator, that no
    /// keyword tells apart.
    fn alike(&mut self, s: &Obj, ptr: &str) {
        for key in ["anyOf", "oneOf"].into_iter().filter(|k| *k == "anyOf" || !s.contains_key("discriminator")) {
            let listed = s.get(key).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            // Every branch of such an `anyOf` decodes: nothing is lost.
            if key == "anyOf" && ties(self.doc, listed) {
                continue;
            }
            let branches = listed.iter().enumerate();
            let objects: Vec<(String, Object)> =
                branches.filter_map(|(i, b)| Some((name(b, i), self.object(b, &mut vec![])?))).collect();
            for (i, (a, x)) in objects.iter().enumerate() {
                let overlaps = objects[i + 1..].iter().filter(|(_, y)| !x.apart(y));
                for (b, _) in overlaps.filter(|(_, y)| key == "oneOf" || !(x.keeps(y) || y.keeps(x))) {
                    let outcome = if key == "oneOf" {
                        "and `oneOf` refuses it"
                    } else {
                        "and on a tie it loses what only one of them declares"
                    };
                    let keep = if key == "oneOf" { "" } else { ", or set `keep_unknown_properties = true`" };
                    self.out.push((
                        join(ptr, key),
                        format!(
                            "a value can match both {a} and {b}, {outcome}. Add a required property or a `const` tag \
                             to tell them apart{keep}."
                        ),
                    ));
                }
            }
        }
    }

    /// Pushes a warning for each `oneOf` branch whose `const` or `enum` value another branch of only a `type` accepts
    /// too: `oneOf` refuses that value, which matches both. `anyOf` is what accepts a known value or any other.
    fn listed_and_open(&mut self, s: &Obj, ptr: &str) {
        let Some(branches) = s.get("oneOf").and_then(Value::as_array) else { return };
        let plain: Vec<Value> = branches.iter().map(|b| self.plain(b)).collect();
        let listed = |b: &Value| -> Vec<Value> {
            match (b.get("const"), b.get("enum")) {
                (Some(c), _) => vec![c.clone()],
                (None, Some(Value::Array(values))) => values.clone(),
                (None, _) => vec![],
            }
        };
        for (i, fixed) in plain.iter().enumerate() {
            for value in listed(fixed) {
                let open = plain
                    .iter()
                    .enumerate()
                    .find(|(j, b)| *j != i && open_type(b).is_some_and(|t| super::enum_type::is(&value, t)));
                if let Some((j, _)) = open {
                    let (a, b) = (name(&branches[i], i), name(&branches[j], j));
                    self.out.push((
                        join(ptr, "oneOf"),
                        format!("`{value}` matches both {a} and {b}, so `oneOf` refuses it: use `anyOf` to accept a listed value or any other"),
                    ));
                }
            }
        }
    }

    /// Returns the branches of the `oneOf` of `s` that are the same schema as an earlier one once their `$ref`s are
    /// followed and their annotations dropped, each with that earlier one, and whether every branch has such a twin.
    fn twins(&self, s: &Obj) -> (Vec<(String, String)>, bool) {
        let Some(branches) = s.get("oneOf").and_then(Value::as_array) else { return (vec![], false) };
        let plain: Vec<Value> = branches.iter().map(|b| self.plain(b)).collect();
        let twin_of = |i: usize| (0..plain.len()).find(|j| *j != i && plain[*j] == plain[i]);
        let pairs = (0..plain.len())
            .filter_map(|i| twin_of(i).filter(|j| *j < i).map(|j| (name(&branches[j], j), name(&branches[i], i))))
            .collect();
        (pairs, !plain.is_empty() && (0..plain.len()).all(|i| twin_of(i).is_some()))
    }

    /// Returns `branch` with its `$ref`s to whole schemas followed and its annotations dropped.
    fn plain(&self, branch: &Value) -> Value {
        let mut seen = vec![];
        let mut b = branch;
        while let Some(r) = b.get("$ref").and_then(Value::as_str)
            && b.as_object().is_some_and(|o| o.keys().all(|k| k == "$ref" || annotation(k)))
            && !seen.contains(&r)
            && let Some(t) = self.doc.get(r)
        {
            seen.push(r);
            b = t;
        }
        without_annotations(b, "")
    }

    /// Returns whether the branch through `$ref`s and `allOf` members fixes `prop` to one value. `seen` contains the
    /// `$ref`s on the way: one met again is a cycle, which fixes nothing more.
    fn pins(&self, branch: &Value, prop: &str, seen: &mut Vec<String>) -> bool {
        let branch = match branch.get("$ref").and_then(Value::as_str) {
            Some(r) if seen.iter().any(|s| s == r) => return false,
            Some(r) => match self.doc.get(r) {
                Some(t) => {
                    seen.push(r.to_owned());
                    let pinned = self.pins(t, prop, seen);
                    seen.pop();
                    return pinned;
                }
                None => return false,
            },
            None => branch,
        };
        let own = branch.get("properties").and_then(|p| p.get(prop)).is_some_and(crate::json::fixes_one_value);
        own || branch.get("allOf").and_then(Value::as_array).is_some_and(|m| m.iter().any(|m| self.pins(m, prop, seen)))
    }

    /// Returns the values that `branch` allows for `prop`: its `const`, or the list of its `enum`. `None` when it
    /// allows any.
    fn tag_values(&self, branch: &Value, prop: &str, seen: &mut Vec<String>) -> Option<Vec<Value>> {
        if let Some(r) = branch.get("$ref").and_then(Value::as_str) {
            if seen.iter().any(|s| s == r) {
                return None;
            }
            seen.push(r.to_owned());
            let values = self.doc.get(r).map(|target| self.tag_values(target, prop, seen));
            seen.pop();
            return values.flatten();
        }
        let own =
            branch.get("properties").and_then(|p| p.get(prop)).and_then(|s| match (s.get("const"), s.get("enum")) {
                (Some(c), _) => Some(vec![c.clone()]),
                (None, Some(Value::Array(values))) => Some(values.clone()),
                (None, _) => None,
            });
        if own.is_some() {
            return own;
        }
        for member in branch.get("allOf").and_then(Value::as_array).into_iter().flatten() {
            if let Some(values) = self.tag_values(member, prop, seen) {
                return Some(values);
            }
        }
        None
    }
}

/// Returns the `type` of a branch that holds only a `type`: it accepts every value of that type.
fn open_type(branch: &Value) -> Option<&str> {
    let o = branch.as_object().filter(|o| o.len() == 1)?;
    o.get("type")?.as_str()
}

/// Is `key` a keyword that never changes which values a schema accepts?
fn annotation(key: &str) -> bool {
    ANNOTATIONS.contains(&key) || key.starts_with("x-")
}

/// Returns `v`, found under the key `parent`, without its annotations. Data and the names of a map of schemas stay.
fn without_annotations(v: &Value, parent: &str) -> Value {
    let names = matches!(parent, "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas");
    match v {
        Value::Object(o) => Value::Object(
            (o.iter())
                .filter(|(k, _)| names || !annotation(k))
                .map(|(k, x)| {
                    let x = if crate::json::is_data(parent, k) { x.clone() } else { without_annotations(x, k) };
                    (k.clone(), x)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|x| without_annotations(x, parent)).collect()),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => v.clone(),
    }
}

/// Returns how a message names branch `i`: its `$ref` or its position.
fn name(branch: &Value, i: usize) -> String {
    branch.get("$ref").and_then(Value::as_str).map_or_else(|| format!("#{i}"), String::from)
}

impl Visit for Found<'_> {
    fn schema(&mut self, s: &mut Obj, ptr: &str) {
        let (twins, all) = self.twins(s);
        if all {
            self.errors.push((
                join(ptr, "oneOf"),
                "each branch is the same schema as another, so a value matches two or none and `oneOf` refuses every \
                 value: tell them apart with a `const` tag or a required property"
                    .to_owned(),
            ));
            return;
        }
        for (a, b) in twins {
            self.out.push((
                join(ptr, "oneOf"),
                format!("{a} and {b} are the same schema, so `oneOf` refuses every value of it: remove one"),
            ));
        }
        self.alike(s, ptr);
        self.listed_and_open(s, ptr);
        let Some(prop) = s.get("discriminator").and_then(|d| d.get("propertyName")).and_then(Value::as_str) else {
            return;
        };
        let Some(branches) = s.get("oneOf").and_then(Value::as_array) else { return };
        if branches.len() < 2 {
            return;
        }
        // Tags that no two branches share tell every value apart, as a `const` in each would.
        let tags: Option<Vec<Vec<Value>>> = branches.iter().map(|b| self.tag_values(b, prop, &mut vec![])).collect();
        let shared = |tags: &[Vec<Value>]| {
            tags.iter().enumerate().any(|(i, a)| tags[i + 1..].iter().any(|b| a.iter().any(|v| b.contains(v))))
        };
        if tags.is_some_and(|tags| !shared(&tags)) {
            return;
        }
        let loose: Vec<String> = branches
            .iter()
            .enumerate()
            .filter(|(_, b)| !self.pins(b, prop, &mut vec![]))
            .map(|(i, b)| name(b, i))
            .collect();
        // Two branches that only the tag tells apart, and one leaves it open: a value can match both.
        let rest = |b: &Value| {
            self.object(b, &mut vec![]).map(|mut o| {
                o.properties.remove(prop);
                o.required.remove(prop);
                o.values.remove(prop);
                o.types.remove(prop);
                o
            })
        };
        let objects: Vec<(String, Option<Object>)> =
            branches.iter().enumerate().map(|(i, b)| (name(b, i), rest(b))).collect();
        let tied = objects.iter().enumerate().find_map(|(i, (a, x))| {
            objects[i + 1..].iter().find_map(|(b, y)| {
                let open = loose.contains(a) || loose.contains(b);
                (open && x.as_ref().zip(y.as_ref()).is_some_and(|(x, y)| !x.apart(y))).then(|| (a.clone(), b.clone()))
            })
        });
        if let Some((a, b)) = tied {
            self.out.push((
                join(ptr, "oneOf"),
                format!(
                    "{a} and {b} differ only by `{prop}`, which is not fixed, so `oneOf` refuses a value that fits both: pin `{prop}` with `const` in each branch"
                ),
            ));
        } else if !loose.is_empty() {
            self.out.push((
                join(ptr, "oneOf"),
                format!(
                    "a value can match more than one branch: `{prop}` is not fixed with `const` in {}. `oneOf` needs \
                     exactly one match and the discriminator does not change that (3.2), so such a value is refused",
                    loose.join(", ")
                ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn warnings(doc: Value) -> Vec<String> {
        let mut d = Diagnostics::default();
        check(&Doc::new(doc), &mut d);
        d.iter().map(|x| x.message.clone()).collect()
    }

    /// A closed branch still accepts a value of the properties that both declare: it tells two branches apart only
    /// when the other requires a property that it does not declare. A string branch keeps the union an enum, which keeps one
    /// object on a tie.
    #[test]
    fn a_closed_branch_still_overlaps_a_wider_one() {
        let union = |b: Value| {
            json!({"openapi": "3.2.0", "components": {"schemas": {"U": {"anyOf": [
                {"type": "object", "additionalProperties": false, "properties": {"a": {"type": "string"}}}, b, {"type": "string"}]}}}})
        };
        let wider = json!({"type": "object", "properties": {"a": {"type": "string"}, "b": {"type": "string"}}});
        assert_eq!(warnings(union(wider.clone())).len(), 0, "`{{\"a\": \"x\"}}` matches both: the wider keeps all");
        let other = json!({"type": "object", "properties": {"b": {"type": "string"}}});
        let tie = warnings(union(other));
        assert_eq!(tie.len(), 1, "`{{\"a\": \"x\", \"b\": \"y\"}}` keeps one of them on a tie");
        assert!(
            tie[0].ends_with(
                "Add a required property or a `const` tag to tell them apart, or set `keep_unknown_properties = true`."
            ),
            "{tie:?}"
        );
        let one_of = |b: Value| {
            json!({"openapi": "3.2.0", "components": {"schemas": {"U": {"oneOf": [
                {"type": "object", "properties": {"a": {"type": "string"}}}, b]}}}})
        };
        let refused = warnings(one_of(wider));
        assert!(refused.len() == 1 && refused[0].contains("`oneOf` refuses it"), "{refused:?}");
        let needs_b = json!({"type": "object", "required": ["b"], "properties": {"b": {"type": "string"}}});
        assert_eq!(warnings(union(needs_b)), Vec::<String>::new());
    }

    #[test]
    fn branches_that_do_not_pin_the_tag_are_named() {
        let item = |tag: Value| json!({"type": "object", "properties": {"kind": tag, "name": {"type": "string"}}});
        let loose = json!({"openapi": "3.2.0", "components": {"schemas": {
            "Item": {"oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
                    "discriminator": {"propertyName": "kind"}},
            "Candle": item(json!({"type": "string"})),
            "Jar": {"allOf": [item(json!({"const": "jar"})),
                {"required": ["glass"], "properties": {"glass": {"type": "boolean"}}}]}
        }}});
        let w = warnings(loose);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("#/components/schemas/Candle") && !w[0].contains("Jar"), "{w:?}");
        let pinned = json!({"openapi": "3.2.0", "components": {"schemas": {
            "Item": {"oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
                    "discriminator": {"propertyName": "kind"}},
            "Candle": item(json!({"enum": ["candle"]})), "Jar": item(json!({"const": "jar"}))
        }}});
        assert_eq!(warnings(pinned), Vec::<String>::new());
    }

    /// A listed value that a branch of only a `type` also accepts matches two branches: `oneOf` refuses it, so it warns.
    /// `anyOf` accepts it, so it does not.
    #[test]
    fn a_listed_value_that_an_open_branch_accepts_is_a_warning() {
        let model = |key: &str| {
            json!({"openapi": "3.2.0", "components": {"schemas": {"Model": {key: [
                {"type": "string"}, {"const": "model-a"}, {"enum": ["model-b", 7]}
            ]}}}})
        };
        let w = warnings(model("oneOf"));
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("`\"model-a\"` matches both #1 and #0, so `oneOf` refuses it"), "{w:?}");
        assert!(w[1].starts_with("`\"model-b\"` matches both"), "7 is no string: {w:?}");
        assert_eq!(warnings(model("anyOf")), Vec::<String>::new());
    }

    /// Two `anyOf` branches that require a property whose `enum`s share no value never tie. A shared value still does when a string branch keeps the union an enum.
    #[test]
    fn any_of_branches_whose_required_enums_never_overlap_never_tie() {
        let deleted = |kind: &str, extra: &str| {
            json!({"type": "object", "required": ["object", "deleted"], "properties": {
                "object": {"type": "string", "enum": [kind]}, "deleted": {"type": "boolean"}, extra: {"type": "string"}}})
        };
        let union = |a: Value, b: Value| json!({"openapi": "3.2.0", "components": {"schemas": {"U": {"anyOf": [a, b, {"type": "string"}]}}}});
        let apart = union(deleted("bank_account", "bank_name"), deleted("card", "brand"));
        assert_eq!(warnings(apart), Vec::<String>::new());
        assert_eq!(warnings(union(deleted("card", "bank_name"), deleted("card", "brand"))).len(), 1);
    }

    /// Tag enums that no two branches share tell every value apart: no warning. A value in two of them still warns.
    #[test]
    fn tags_whose_enums_never_overlap_are_fixed() {
        let item = |values: Value| json!({"type": "object", "properties": {"type": {"enum": values}, "name": {"type": "string"}}});
        let doc = |product: Value, variant: Value| {
            json!({"openapi": "3.2.0", "components": {"schemas": {
                "Item": {"oneOf": [{"$ref": "#/components/schemas/Product"}, {"$ref": "#/components/schemas/Variant"}],
                        "discriminator": {"propertyName": "type"}},
                "Product": item(product), "Variant": item(variant)
            }}})
        };
        let apart = doc(json!(["honey", "course", "tasting"]), json!(["size", "color", "edition"]));
        assert_eq!(warnings(apart), Vec::<String>::new());
        let shared = doc(json!(["honey", "size"]), json!(["size", "color"]));
        assert_eq!(warnings(shared).len(), 1);
    }

    /// A branch that pins its tag through a long chain of `$ref`s and `allOf` members pins it: every link is
    /// followed until one repeats, and a cycle pins nothing.
    #[test]
    fn a_tag_pinned_through_a_long_chain_is_pinned() {
        let mut schemas = serde_json::Map::new();
        schemas.insert(
            "Item".into(),
            json!({"oneOf": [{"$ref": "#/components/schemas/D0"}, {"$ref": "#/components/schemas/Candle"}],
                "discriminator": {"propertyName": "kind"}}),
        );
        schemas.insert("Candle".into(), json!({"type": "object", "properties": {"kind": {"const": "candle"}}}));
        for i in 0..20 {
            schemas.insert(format!("D{i}"), json!({"allOf": [{"$ref": format!("#/components/schemas/D{}", i + 1)}]}));
        }
        schemas.insert("D20".into(), json!({"type": "object", "properties": {"kind": {"const": "jar"}}}));
        let doc = json!({"openapi": "3.2.0", "components": {"schemas": schemas.clone()}});
        assert_eq!(warnings(doc), Vec::<String>::new());
        schemas.insert("D20".into(), json!({"$ref": "#/components/schemas/D0"}));
        let cycle = json!({"openapi": "3.2.0", "components": {"schemas": schemas}});
        assert_eq!(warnings(cycle).len(), 1, "a cycle pins nothing");
    }
}
