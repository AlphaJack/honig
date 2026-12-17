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
//! value matches both. A warning says so. When every branch has such a duplicate, the `oneOf` refuses every value: an error.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json::{Category, Doc, Fields, Keyword, Member, Pointer, array, describes, join};
use crate::walk::{self, Obj, Visit};

/// Warns about each discriminated `oneOf` with a branch that does not pin its tag, and about each union with two
/// object branches that nothing tells apart. Reports each `oneOf` whose every branch has a duplicate.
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

struct Found<'a> {
    doc: &'a Doc,
    out: Vec<(Pointer, String)>,
    errors: Vec<(Pointer, String)>,
}

/// What tells an object branch apart: its properties, the required ones, the `const` or `enum` and `type` of each, and
/// the properties that a `not` with `required` refuses. Being closed does not: a closed branch still accepts a value of
/// the properties that both declare.
#[derive(Default)]
struct Object {
    properties: BTreeSet<String>,
    required: BTreeSet<String>,
    values: BTreeMap<String, Vec<Value>>,
    types: BTreeMap<String, BTreeSet<String>>,
    schemas: BTreeMap<String, Value>,
    /// Each property that `not: {required: [p]}` refuses, with the types that the `not` gives it: `None` refuses any.
    refused: BTreeMap<String, Option<BTreeSet<String>>>,
}

impl Object {
    /// Can no value match both `self` and `other`? A required property of one that the other does not declare, types
    /// otherwise or refuses, or a property whose `const` or `enum` values the other never allows, tells them apart.
    fn apart(&self, other: &Self) -> bool {
        let missing = |a: &Self, b: &Self| {
            a.required.iter().any(|r| {
                let types = a.types.get(r);
                !b.properties.contains(r)
                    || types.zip(b.types.get(r)).is_some_and(|(t, u)| both(t, u).is_empty())
                    || b.refused.get(r).is_some_and(|refused| {
                        refused.as_ref().is_none_or(|u| types.is_some_and(|t| t.iter().all(|x| within(x, u))))
                    })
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
        if let Some(r) = branch.keyword(Keyword::Ref).and_then(Value::as_str) {
            if seen.iter().any(|s| s == r) {
                return Some(Object::default());
            }
            seen.push(r.to_owned());
            let found = self.doc.get(r).and_then(|t| self.object(t, seen));
            seen.pop();
            return found;
        }
        let typed = branch.keyword(Keyword::Type).and_then(Value::as_str);
        if typed.is_some_and(|t| t != "object") || (typed.is_none() && branch.keyword(Keyword::Properties).is_none()) {
            return None;
        }
        let mut o = Object::default();
        for (name, p) in branch.keyword(Keyword::Properties).and_then(Value::as_object).into_iter().flatten() {
            o.properties.insert(name.clone());
            o.schemas.insert(name.clone(), p.clone());
            let (values, types) = self.allowed(p);
            if let Some(values) = values {
                o.values.insert(name.clone(), values);
            }
            if let Some(types) = types {
                o.types.insert(name.clone(), types);
            }
        }
        o.required.extend(array(branch, Keyword::Required).filter_map(Value::as_str).map(String::from));
        if let Some(not) = branch.keyword(Keyword::Not)
            && let [Value::String(refused)] = &array(not, Keyword::Required).cloned().collect::<Vec<_>>()[..]
        {
            let types = not.keyword(Keyword::Properties).and_then(|p| p.get(refused)).and_then(|p| self.allowed(p).1);
            o.refused.insert(refused.clone(), types);
        }
        for m in array(branch, Keyword::AllOf) {
            let m = self.object(m, seen).unwrap_or_default();
            o.properties.extend(m.properties);
            o.required.extend(m.required);
            o.values.extend(m.values);
            o.types.extend(m.types);
            o.schemas.extend(m.schemas);
            o.refused.extend(m.refused);
        }
        (!o.properties.is_empty()).then_some(o)
    }

    /// Records an error for each two object branches of an `anyOf`, or of a `oneOf` without a discriminator, that no
    /// keyword tells apart.
    fn alike(&mut self, s: &Obj, ptr: &Pointer) {
        for key in [Keyword::AnyOf, Keyword::OneOf]
            .into_iter()
            .filter(|k| *k == Keyword::AnyOf || !s.has(Keyword::Discriminator))
        {
            let listed = s.keyword(key).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            // Every branch of such an `anyOf` decodes: nothing is lost.
            if key == Keyword::AnyOf && ties(self.doc, listed) {
                continue;
            }
            let branches = listed.iter().enumerate();
            let objects: Vec<(String, Object)> =
                branches.filter_map(|(i, b)| Some((name(b, i), self.object(b, &mut vec![])?))).collect();
            for (i, (a, x)) in objects.iter().enumerate() {
                let overlaps = objects[i + 1..].iter().filter(|(_, y)| !x.apart(y));
                for (b, _) in overlaps.filter(|(_, y)| key == Keyword::OneOf || !(x.keeps(y) || y.keeps(x))) {
                    let outcome = if key == Keyword::OneOf {
                        "and `oneOf` refuses it"
                    } else {
                        "and on a tie it loses what only one of them declares"
                    };
                    let keep = if key == Keyword::OneOf {
                        ", or use `anyOf` to accept a value that matches both"
                    } else {
                        ", or set `keep_unknown_properties = true`"
                    };
                    self.out.push((
                        join(ptr, key.as_str()),
                        format!(
                            "a value can match both {a} and {b}, {outcome}. Add a required property or a `const` tag \
                             to tell them apart{keep}"
                        ),
                    ));
                }
            }
        }
    }

    /// Pushes a warning for each `oneOf` branch whose `const` or `enum` value another branch of only a `type` accepts
    /// too: `oneOf` refuses that value, which matches both. `anyOf` is what accepts a known value or any other.
    fn listed_and_open(&mut self, s: &Obj, ptr: &Pointer) {
        let Some(branches) = s.keyword(Keyword::OneOf).and_then(Value::as_array) else { return };
        let plain: Vec<Value> = branches.iter().map(|b| self.plain(b)).collect();
        let listed = |b: &Value| -> Vec<Value> {
            match (b.keyword(Keyword::Const), b.keyword(Keyword::Enum)) {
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
                        join(ptr, Keyword::OneOf.as_str()),
                        format!(
                            "`{value}` matches both {a} and {b}, so `oneOf` refuses it. Use `anyOf` to accept a \
                             listed value or any other"
                        ),
                    ));
                }
            }
        }
    }

    /// Returns the branches of the `oneOf` of `s` that are the same schema as an earlier one once their `$ref`s are
    /// followed and their annotations dropped, each with that earlier one, and whether every branch has such a duplicate.
    fn duplicates(&self, s: &Obj) -> (Vec<(String, String)>, bool) {
        let Some(branches) = s.keyword(Keyword::OneOf).and_then(Value::as_array) else { return (vec![], false) };
        let plain: Vec<Value> = branches.iter().map(|b| self.plain(b)).collect();
        let duplicate_of = |i: usize| (0..plain.len()).find(|j| *j != i && plain[*j] == plain[i]);
        let pairs = (0..plain.len())
            .filter_map(|i| {
                (0..i).find(|j| plain[*j] == plain[i]).map(|j| (name(&branches[j], j), name(&branches[i], i)))
            })
            .collect();
        (pairs, !plain.is_empty() && (0..plain.len()).all(|i| duplicate_of(i).is_some()))
    }

    /// Returns `branch` with its `$ref`s to whole schemas followed and its annotations dropped.
    fn plain(&self, branch: &Value) -> Value {
        let mut seen = vec![];
        let mut b = branch;
        while let Some(r) = b.keyword(Keyword::Ref).and_then(Value::as_str)
            && b.as_object().is_some_and(|o| o.keys().all(|k| k == Keyword::Ref.as_str() || describes(k)))
            && !seen.contains(&r)
            && let Some(t) = self.doc.get(r)
        {
            seen.push(r);
            b = t;
        }
        without_annotations(b, "")
    }

    /// Does `branch` (through `allOf` members and `$ref`s) fix `prop` with `const` or a one-value `enum`?
    fn pins(&self, branch: &Value, prop: &str) -> bool {
        self.tag_values(branch, prop, &mut vec![]).is_some_and(|values| values.len() == 1)
    }

    /// Returns the values that `branch` allows for `prop`: those of its `const` or `enum`, or of each branch of its
    /// `oneOf` or `anyOf`. `None` when it allows any. `seen` contains the unions on the way: one met again allows any.
    fn tag_values<'v>(&'v self, branch: &'v Value, prop: &str, seen: &mut Vec<&'v Value>) -> Option<Vec<Value>> {
        let own = self.doc.find_in_all_of(branch, |b| self.allowed(b.keyword(Keyword::Properties)?.get(prop)?).0);
        own.or_else(|| {
            let union =
                self.doc.find_in_all_of(branch, |b| b.keyword(Keyword::OneOf).or_else(|| b.keyword(Keyword::AnyOf)))?;
            if seen.iter().any(|s| std::ptr::eq(*s, union)) {
                return None;
            }
            seen.push(union);
            let values = union.as_array()?.iter().map(|b| self.tag_values(b, prop, seen)).collect::<Option<Vec<_>>>();
            seen.pop();
            values.map(|values| values.concat())
        })
    }

    /// Returns the values and the types that schema `s` allows, through `$ref`s and `allOf` members: the values that
    /// every `const` and `enum` on the way lists, and the types that every `type` lists. Each is `None` when nothing
    /// limits it.
    fn allowed(&self, s: &Value) -> (Option<Vec<Value>>, Option<BTreeSet<String>>) {
        let mut parts = vec![];
        self.parts(s, &mut parts, &mut vec![]);
        let mut values: Option<Vec<Value>> = None;
        let mut types: Option<BTreeSet<String>> = None;
        for part in parts {
            let listed = match (part.keyword(Keyword::Const), part.keyword(Keyword::Enum)) {
                (Some(c), _) => Some(vec![c.clone()]),
                (None, Some(Value::Array(listed))) => Some(listed.clone()),
                (None, _) => None,
            };
            if let Some(listed) = listed {
                values = Some(match values {
                    Some(before) => before.into_iter().filter(|v| listed.contains(v)).collect(),
                    None => listed,
                });
            }
            let typed: Option<BTreeSet<String>> = match part.keyword(Keyword::Type) {
                Some(Value::String(t)) => Some(BTreeSet::from([t.clone()])),
                Some(Value::Array(listed)) => Some(listed.iter().filter_map(Value::as_str).map(String::from).collect()),
                _ => None,
            };
            if let Some(typed) = typed {
                types = Some(types.map_or_else(|| typed.clone(), |before| both(&before, &typed)));
            }
        }
        (values, types)
    }

    /// Pushes `s` and each schema that it applies through `$ref`s and `allOf` members. `seen` contains the `$ref`s on
    /// the way: one met again is a cycle, which adds nothing.
    fn parts<'v>(&'v self, s: &'v Value, out: &mut Vec<&'v Value>, seen: &mut Vec<&'v str>) {
        out.push(s);
        for m in array(s, Keyword::AllOf) {
            self.parts(m, out, seen);
        }
        if let Some(r) = s.keyword(Keyword::Ref).and_then(Value::as_str).filter(|r| !seen.contains(r))
            && let Some(target) = self.doc.get(r)
        {
            seen.push(r);
            self.parts(target, out, seen);
            seen.pop();
        }
    }
}

/// Returns the `type` of a branch that holds only a `type`: it accepts every value of that type.
fn open_type(branch: &Value) -> Option<&str> {
    let o = branch.as_object().filter(|o| o.len() == 1)?;
    o.keyword(Keyword::Type)?.as_str()
}

/// Returns `v`, found under the key `parent`, without its annotations. Data and the names of a map of schemas stay.
fn without_annotations(v: &Value, parent: &str) -> Value {
    let names = Keyword::of(parent).is_some_and(|k| k.is(Category::SchemaMap));
    match v {
        Value::Object(o) => Value::Object(
            (o.iter())
                .filter(|(k, _)| names || !describes(k))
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
/// Does type `t` accept only values that one of `types` accepts? An `integer` is a `number`.
fn within(t: &str, types: &BTreeSet<String>) -> bool {
    types.contains(t) || (t == "integer" && types.contains("number"))
}

/// Returns the types whose values both `a` and `b` accept.
fn both(a: &BTreeSet<String>, b: &BTreeSet<String>) -> BTreeSet<String> {
    let narrow =
        |x: &BTreeSet<String>, y: &BTreeSet<String>| x.iter().filter(|t| within(t, y)).cloned().collect::<Vec<_>>();
    narrow(a, b).into_iter().chain(narrow(b, a)).collect()
}

fn name(branch: &Value, i: usize) -> String {
    branch.keyword(Keyword::Ref).and_then(Value::as_str).map_or_else(|| format!("#{i}"), String::from)
}

impl Visit for Found<'_> {
    fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
        let (duplicates, all) = self.duplicates(s);
        if all {
            self.errors.push((
                join(ptr, Keyword::OneOf.as_str()),
                "each branch is the same schema as another, so a value matches two or none and `oneOf` refuses every \
                 value: tell them apart with a `const` tag or a required property"
                    .to_owned(),
            ));
            return;
        }
        for (a, b) in duplicates {
            self.out.push((
                join(ptr, Keyword::OneOf.as_str()),
                format!("{a} and {b} are the same schema, so `oneOf` refuses every value of it. Remove one"),
            ));
        }
        self.alike(s, ptr);
        self.listed_and_open(s, ptr);
        let Some(prop) =
            s.keyword(Keyword::Discriminator).and_then(|d| d.keyword(Member::PropertyName)).and_then(Value::as_str)
        else {
            return;
        };
        let Some(branches) = s.keyword(Keyword::OneOf).and_then(Value::as_array) else { return };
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
        let loose: Vec<String> =
            branches.iter().enumerate().filter(|(_, b)| !self.pins(b, prop)).map(|(i, b)| name(b, i)).collect();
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
                join(ptr, Keyword::OneOf.as_str()),
                format!(
                    "{a} and {b} differ only by `{prop}`, which is not fixed, so `oneOf` refuses a value that fits both: pin `{prop}` with `const` in each branch"
                ),
            ));
        } else if !loose.is_empty() {
            self.out.push((
                join(ptr, Keyword::OneOf.as_str()),
                format!(
                    "a value can match more than one branch: `{prop}` is not fixed with `const` in {}. `oneOf` needs \
                     exactly one match and the discriminator does not change that (3.2), so such a value is refused. \
                     Fix `{prop}` with `const` in each branch",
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
                "Add a required property or a `const` tag to tell them apart, or set `keep_unknown_properties = true`"
            ),
            "{tie:?}"
        );
        let one_of = |b: Value| {
            json!({"openapi": "3.2.0", "components": {"schemas": {"U": {"oneOf": [
                {"type": "object", "properties": {"a": {"type": "string"}}}, b]}}}})
        };
        let refused = warnings(one_of(wider));
        assert!(refused.len() == 1 && refused[0].contains("`oneOf` refuses it"), "{refused:?}");
        assert!(refused[0].ends_with("or use `anyOf` to accept a value that matches both"), "{refused:?}");
        let needs_b = json!({"type": "object", "required": ["b"], "properties": {"b": {"type": "string"}}});
        assert_eq!(warnings(union(needs_b)), Vec::<String>::new());
    }

    /// Only an object branch can tie: one typed otherwise is no object. A scalar branch keeps the union an enum.
    #[test]
    fn only_object_branches_tie() {
        let union =
            |branches: Value| json!({"openapi": "3.2.0", "components": {"schemas": {"U": {"anyOf": branches}}}});
        let (a, b) = (json!({"a": {"type": "string"}}), json!({"b": {"type": "string"}}));
        assert_eq!(
            warnings(union(json!([{"properties": a}, {"properties": b}, {"type": "string"}]))).len(),
            1,
            "untyped objects tie"
        );
        let typed =
            json!([{"type": "string", "properties": a}, {"type": "object", "properties": b}, {"type": "integer"}]);
        assert_eq!(warnings(union(typed)), Vec::<String>::new());
    }

    /// A required property whose types the other branch never gives it tells two branches apart. An `integer` is a
    /// `number`, and a `type` may list several.
    #[test]
    fn a_required_property_of_other_types_tells_branches_apart() {
        let union = |sku: Value| {
            json!({"openapi": "3.2.0", "components": {"schemas": {"U": {"anyOf": [
                {"type": "object", "required": ["sku"], "properties": {"sku": {"type": "integer"}, "a": {"type": "string"}}},
                {"type": "object", "properties": {"sku": sku, "b": {"type": "string"}}}, {"type": "string"}]}}}})
        };
        assert_eq!(warnings(union(json!({"type": "string"}))), Vec::<String>::new());
        assert_eq!(warnings(union(json!({"type": ["string", "null"]}))), Vec::<String>::new());
        assert_eq!(warnings(union(json!({"type": "number"}))).len(), 1, "an integer is a number");
    }

    /// A branch that leaves the tag open ties with each other branch that only the tag tells apart, in a union of any
    /// size.
    #[test]
    fn an_open_tag_ties_with_a_pinned_one() {
        let item = |tag: Value| json!({"type": "object", "properties": {"kind": tag, "name": {"type": "string"}}});
        let doc = json!({"openapi": "3.2.0", "components": {"schemas": {"Item": {
            "oneOf": [item(json!({"const": "candle"})), item(json!({"type": "string"})), item(json!({"const": "jar"}))],
            "discriminator": {"propertyName": "kind"}}}}});
        let w = warnings(doc);
        assert!(matches!(w.as_slice(), [one] if one.starts_with("#0 and #1 differ only by `kind`")), "{w:?}");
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

    /// Branches that a tag `enum` behind a `$ref`, an `enum` narrowed through `allOf`, a `not` with `required` or a
    /// property typed through a `$ref` tell apart never warn. A value that both accept still does.
    #[test]
    fn branches_told_apart_through_refs_all_of_and_not_never_warn() {
        let doc = |a: Value, b: Value, extra: Value| {
            let mut schemas = json!({"U": {"oneOf": [a, b]}});
            schemas.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            json!({"openapi": "3.2.0", "components": {"schemas": schemas}})
        };
        let object = |required: &[&str], properties: Value| json!({"type": "object", "required": required, "properties": properties});
        let kind = |r: &str| {
            object(
                &["kind"],
                json!({"kind": {"$ref": format!("#/components/schemas/{r}")}, "name": {"type": "string"}}),
            )
        };
        let kinds = json!({"Jar": {"type": "string", "enum": ["jar"]}, "Other": {"type": "string", "enum": ["candle", "soap"]}});
        assert_eq!(warnings(doc(kind("Jar"), kind("Other"), kinds.clone())), Vec::<String>::new());
        assert_eq!(warnings(doc(kind("Jar"), kind("Jar"), kinds)).len(), 1);
        let step = |op: &str| {
            object(&["operation"], json!({"operation": {"allOf": [{"enum": ["add", "set"]}, {"enum": [op]}]}}))
        };
        assert_eq!(warnings(doc(step("add"), step("set"), json!({}))), Vec::<String>::new());
        assert_eq!(warnings(doc(step("add"), step("add"), json!({}))).len(), 1);
        let source = |required: &str, refused: Option<&str>| {
            let mut s = object(&[required], json!({"url": {"type": "string"}, "html": {"type": "string"}}));
            if let Some(refused) = refused {
                s["not"] = json!({"required": [refused], "properties": {refused: {"type": "string"}}});
            }
            s
        };
        assert_eq!(warnings(doc(source("url", Some("html")), source("html", None), json!({}))), Vec::<String>::new());
        assert_eq!(warnings(doc(source("url", None), source("html", None), json!({}))).len(), 1);
        let result = |r: Value| object(&["result"], json!({"result": r}));
        let job = json!({"Job": {"type": "object", "properties": {"id": {"type": "string"}}}});
        let items = json!({"type": "array", "items": {"type": "string"}});
        assert_eq!(
            warnings(doc(result(items), result(json!({"$ref": "#/components/schemas/Job"})), job.clone())),
            Vec::<String>::new()
        );
        assert_eq!(warnings(doc(result(json!({"type": "number"})), result(json!({"type": "integer"})), job)).len(), 1);
    }

    /// A discriminated branch that is itself a `oneOf` allows the tags of its branches: tags that no other branch
    /// allows tell it apart.
    #[test]
    fn a_branch_that_is_a_one_of_allows_the_tags_of_its_branches() {
        let item = |tag: &str| json!({"type": "object", "required": ["type"], "properties": {"type": {"type": "string", "enum": [tag]}}});
        let doc = |nested: &str| {
            json!({"openapi": "3.2.0", "components": {"schemas": {
                "Export": {"oneOf": [{"$ref": "#/components/schemas/Worker"}, {"$ref": "#/components/schemas/Stored"}],
                        "discriminator": {"propertyName": "type"}},
                "Worker": item("worker"),
                "Stored": {"oneOf": [item(nested), {"allOf": [item(nested), {"properties": {"state": {"const": "deleted"}}, "required": ["state"]}]}]}
            }}})
        };
        assert_eq!(warnings(doc("stored")), Vec::<String>::new());
        assert_eq!(warnings(doc("worker")).len(), 1);
    }

    /// A tag pinned beside a `$ref` pins it: the keywords beside a `$ref` apply with it.
    #[test]
    fn a_tag_pinned_beside_a_ref_is_pinned() {
        let branch = |tag: &str| json!({"$ref": "#/components/schemas/Base", "properties": {"kind": {"const": tag}}});
        let doc = json!({"openapi": "3.2.0", "components": {"schemas": {
            "Item": {"oneOf": [branch("candle"), branch("jar")], "discriminator": {"propertyName": "kind"}},
            "Base": {"type": "object", "properties": {"kind": {"type": "string"}, "name": {"type": "string"}}}
        }}});
        assert_eq!(warnings(doc), Vec::<String>::new());
    }
}
