//! Schemas that apply themselves to the same value.
//!
//! A `$ref` that leads back to its own schema through `allOf`, `anyOf`, `oneOf`, `not`, `if`, `then`, `else` or
//! `dependentSchemas` alone, and never through `properties` or `items`, checks that schema again on the same value
//! without end. JSON Schema 2020-12 section 9.4.1 leaves its meaning undefined. Where such a schema meets itself again
//! on the same value, it accepts no value there: the least meaning, which `allOf` and `anyOf` keep. A cycle through
//! `oneOf`, `not` or `if` has no such meaning: a branch that accepts nothing changes what the others mean. It is an
//! error.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::diag::Diagnostics;
use crate::ir::types::scc;
use crate::json::{
    Category, Doc, Fields, Keyword, Pointer, array, escape_token, is_data, join, percent_decode, pointer,
    unescape_token,
};

/// A `$ref` that a schema applies to its own value.
struct Edge {
    /// The pointer of the schema that the `$ref` refers to.
    to: Pointer,
    /// The pointer of the `$ref`.
    at: Pointer,
    /// `oneOf`, `not` or `if` when the `$ref` lies under one: the keyword negates or counts what the `$ref` accepts.
    through: Option<&'static str>,
}

/// Reports each schema that applies itself to the same value and rewrites it to its least meaning, so that neither
/// the generator nor generated code checks it without end.
pub(crate) fn cut(root: &mut Value, diags: &mut Diagnostics) {
    let doc = Doc::new(root.clone());
    let graph = graph(&doc);
    let mut rewritten = vec![];
    for group in cycles(&graph) {
        let negated: Vec<&Edge> =
            (group.iter().flat_map(|p| &graph[p])).filter(|e| e.through.is_some() && group.contains(&e.to)).collect();
        for e in &negated {
            let through = e.through.unwrap_or_default();
            diags.error(
                &e.at,
                format!(
                    "refers back to the schema that it is in, on the same value, through `{through}`: checking it \
                     would never end (JSON Schema 2020-12 section 9.4.1), and a `{through}` has no meaning with the \
                     reference cut. Move the reference under `properties` or `items`, or remove it"
                ),
            );
        }
        if !negated.is_empty() {
            continue;
        }
        rewritten.extend(union(&doc, &group, diags).unwrap_or_else(|| least(&doc, &group, diags)));
    }
    for (p, least) in rewritten {
        if let Some(slot) = root.pointer_mut(&canonical(&p)) {
            *slot = least;
        }
    }
}

/// Returns the `$ref`s that each schema a `$ref` refers to applies to its own value.
fn graph(doc: &Doc) -> BTreeMap<Pointer, Vec<Edge>> {
    let mut targets = BTreeSet::new();
    references(&doc.root, "", &mut |r| {
        if let Some(p) = doc.local_pointer(r) {
            targets.insert(p);
        }
    });
    let mut graph = BTreeMap::new();
    for p in targets {
        let mut out = vec![];
        if let Some(s) = pointer(&doc.root, &p) {
            edges(doc, s, &p, None, &mut out);
        }
        graph.insert(p, out);
    }
    graph
}

/// Calls `f` with each `$ref` of `v`, found under the key `parent`. Data such as `enum` or an example contains none.
fn references(v: &Value, parent: &str, f: &mut dyn FnMut(&str)) {
    match v {
        Value::Object(o) => {
            if let Some(r) = o.keyword(Keyword::Ref).and_then(Value::as_str) {
                f(r);
            }
            o.iter().filter(|(k, _)| !is_data(parent, k)).for_each(|(k, x)| references(x, k, f));
        }
        Value::Array(a) => a.iter().for_each(|x| references(x, parent, f)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Collects the `$ref`s that `s` at `at` applies to its own value into `out`.
fn edges(doc: &Doc, s: &Value, at: &Pointer, through: Option<&'static str>, out: &mut Vec<Edge>) {
    let Some(o) = s.as_object() else { return };
    if let Some(to) = o.keyword(Keyword::Ref).and_then(Value::as_str).and_then(|r| doc.local_pointer(r)) {
        out.push(Edge { to, at: join(at, Keyword::Ref.as_str()), through });
    }
    for (key, sub_at, sub) in in_place(o, at) {
        let negates = matches!(key, Keyword::OneOf | Keyword::Not | Keyword::If).then_some(key.as_str());
        edges(doc, sub, &sub_at, through.or(negates), out);
    }
}

/// Returns the subschemas of `o` at `at` that apply to the same value, with their keyword and pointer.
fn in_place<'a>(o: &'a Map<String, Value>, at: &Pointer) -> Vec<(Keyword, Pointer, &'a Value)> {
    let mut out = vec![];
    for key in [Keyword::AllOf, Keyword::AnyOf, Keyword::OneOf] {
        let base = join(at, key.as_str());
        let items = array(o, key).enumerate();
        out.extend(items.map(|(i, s)| (key, join(&base, &i.to_string()), s)));
    }
    for key in [Keyword::Not, Keyword::If, Keyword::Then, Keyword::Else] {
        out.extend(o.keyword(key).map(|s| (key, join(at, key.as_str()), s)));
    }
    let base = join(at, Keyword::DependentSchemas.as_str());
    let dependent = o.keyword(Keyword::DependentSchemas).and_then(Value::as_object).into_iter().flatten();
    out.extend(dependent.map(|(name, s)| (Keyword::DependentSchemas, join(&base, name), s)));
    out
}

/// Returns the groups of schemas that apply each other to the same value in a cycle.
fn cycles(graph: &BTreeMap<Pointer, Vec<Edge>>) -> Vec<BTreeSet<Pointer>> {
    let keys: Vec<&Pointer> = graph.keys().collect();
    let id: BTreeMap<&str, usize> = keys.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    let next: Vec<Vec<usize>> =
        (graph.values()).map(|edges| edges.iter().filter_map(|e| id.get(e.to.as_str()).copied()).collect()).collect();
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (v, c) in scc(keys.len(), &next).into_iter().enumerate() {
        groups.entry(c).or_default().push(v);
    }
    (groups.into_values())
        .filter(|g| g.len() > 1 || g.iter().any(|v| next[*v].contains(v)))
        .map(|g| g.into_iter().map(|v| keys[v].clone()).collect())
        .collect()
}

/// The warning at a `$ref` that leads back to a schema of its group on the same value.
const CUT: &str = "refers back to the schema that it is in, on the same value: checking it would never end (JSON \
                   Schema 2020-12 section 9.4.1), so here it accepts no value. Remove this `$ref`";

/// Is `k` text for the reader alone ([`Category::Prose`]): a member of a union group may carry it beside its `anyOf`.
fn prose(k: &str) -> bool {
    Keyword::of(k).is_some_and(|k| k.is(Category::Prose))
}

/// Returns each schema of `group` with its least meaning when each member is an `anyOf` whose every branch is a `$ref`
/// into the group or applies none to the value. Each member then accepts what any branch without such a `$ref`
/// accepts, once each. The first member gets that meaning and each other member a `$ref` to it, so the group grows
/// with its size and not its square. `None` for any other group, and for one without such a branch.
fn union(doc: &Doc, group: &BTreeSet<Pointer>, diags: &mut Diagnostics) -> Option<Vec<(Pointer, Value)>> {
    let mut branches = vec![];
    let mut stripped = vec![];
    let mut back = vec![];
    for p in group {
        let o = pointer(&doc.root, p)?.as_object()?;
        if o.keys().any(|k| Keyword::of(k) != Some(Keyword::AnyOf) && !prose(k)) {
            return None;
        }
        for (i, b) in o.keyword(Keyword::AnyOf)?.as_array()?.iter().enumerate() {
            let at = join(&join(p, Keyword::AnyOf.as_str()), &i.to_string());
            let mut out = vec![];
            edges(doc, b, &at, None, &mut out);
            let into = out.iter().filter(|e| group.contains(&e.to)).count();
            let bare = b.as_object().is_some_and(|r| r.len() == 1 && r.has(Keyword::Ref));
            if bare && into == 1 {
                back.push(join(&at, Keyword::Ref.as_str()));
            } else if into > 0 {
                return None;
            } else if !stripped.contains(&without_ids(b.clone())) {
                stripped.push(without_ids(b.clone()));
                branches.push(b.clone());
            }
        }
    }
    let first = group.first()?;
    let annotations = |p: &Pointer| -> Map<String, Value> {
        let o = pointer(&doc.root, p).and_then(Value::as_object).cloned().unwrap_or_default();
        o.into_iter().filter(|(k, _)| prose(k)).collect()
    };
    let mut meaning = match branches.as_slice() {
        [] => return None,
        [Value::Object(one)] => one.clone(),
        _ => Map::from_iter([(Keyword::AnyOf.as_str().to_owned(), Value::Array(branches))]),
    };
    for (k, v) in annotations(first) {
        meaning.entry(k).or_insert(v);
    }
    for at in back {
        diags.warning(at, CUT);
    }
    let reference = Value::String(format!("#{first}"));
    let others = group.iter().skip(1).map(|p| {
        let mut o = annotations(p);
        o.insert(Keyword::Ref.as_str().to_owned(), reference.clone());
        (p.clone(), Value::Object(o))
    });
    Some(std::iter::once((first.clone(), Value::Object(meaning))).chain(others).collect())
}

/// How many copies of a schema one group may inline. Each schema of a group is expanded once per way through the
/// others, which grows as the factorial of the group: a dozen schemas that each refer to all others would not end.
const COPIES: usize = 4096;

/// Returns each schema of `group` with its least meaning and reports what was cut.
fn least(doc: &Doc, group: &BTreeSet<Pointer>, diags: &mut Diagnostics) -> Vec<(Pointer, Value)> {
    let mut e = Expansion { doc, group, cuts: BTreeSet::new(), left: COPIES, exhausted: false };
    let mut out = vec![];
    for p in group {
        let own = pointer(&doc.root, p).cloned().unwrap_or(Value::Bool(true));
        let least = e.expand(&own, p, &mut vec![p.clone()]);
        if e.exhausted {
            let first = group.first().cloned().unwrap_or_default();
            diags.error(
                first,
                format!(
                    "{} schemas apply each other on the same value in too many ways to give each a meaning (JSON \
                     Schema 2020-12 section 9.4.1): move the references between them under `properties` or `items`",
                    group.len()
                ),
            );
            return group.iter().map(|p| (p.clone(), Value::Bool(false))).collect();
        }
        let least = least.unwrap_or_else(|| {
            diags.error(
                p,
                "accepts no value: each way through it refers back to it on the same value (JSON Schema 2020-12 \
                 section 9.4.1)",
            );
            Value::Bool(false)
        });
        out.push((p.clone(), least));
    }
    for at in e.cuts {
        diags.warning(at, CUT);
    }
    out
}

/// The expansion of the schemas of one group.
struct Expansion<'d> {
    doc: &'d Doc,
    group: &'d BTreeSet<Pointer>,
    /// The pointer of each `$ref` cut.
    cuts: BTreeSet<Pointer>,
    /// How many copies may still be inlined.
    left: usize,
    /// Whether one more copy was needed than [`COPIES`].
    exhausted: bool,
}

impl Expansion<'_> {
    /// Returns `s` at `at` with each `$ref` into the group replaced by the schema that it refers to, and each one back
    /// to a schema of `path` cut. `None` when `s` then accepts no value, or when no copy is left.
    fn expand(&mut self, s: &Value, at: &Pointer, path: &mut Vec<Pointer>) -> Option<Value> {
        let Some(o) = s.as_object() else { return Some(s.clone()) };
        let mut out = o.clone();
        let mut all = vec![];
        for (i, m) in array(o, Keyword::AllOf).enumerate() {
            all.push(self.expand(m, &join(&join(at, Keyword::AllOf.as_str()), &i.to_string()), path)?);
        }
        if let Some(Value::Array(a)) = o.keyword(Keyword::AnyOf) {
            let base = join(at, Keyword::AnyOf.as_str());
            let left: Vec<Value> = (a.iter().enumerate())
                .filter_map(|(i, b)| self.expand(b, &join(&base, &i.to_string()), path))
                .collect();
            if left.is_empty() {
                return None;
            }
            out.insert(Keyword::AnyOf.as_str().to_owned(), Value::Array(left));
        }
        for key in [Keyword::Then.as_str(), Keyword::Else.as_str()] {
            if let Some(sub) = o.get(key) {
                out.insert(key.to_owned(), self.expand(sub, &join(at, key), path).unwrap_or(Value::Bool(false)));
            }
        }
        if let Some(Value::Object(m)) = o.keyword(Keyword::DependentSchemas) {
            let base = join(at, Keyword::DependentSchemas.as_str());
            let least = (m.iter())
                .map(|(name, sub)| {
                    (name.clone(), self.expand(sub, &join(&base, name), path).unwrap_or(Value::Bool(false)))
                })
                .collect();
            out.insert(Keyword::DependentSchemas.as_str().to_owned(), Value::Object(least));
        }
        let reference = o.keyword(Keyword::Ref).and_then(Value::as_str).and_then(|r| self.doc.local_pointer(r));
        if let Some(to) = reference.filter(|to| self.group.contains(to)) {
            if path.contains(&to) {
                self.cuts.insert(join(at, Keyword::Ref.as_str()));
                return None;
            }
            if self.left == 0 {
                self.exhausted = true;
                return None;
            }
            self.left -= 1;
            let target = pointer(&self.doc.root, &to).cloned().unwrap_or(Value::Bool(true));
            path.push(to.clone());
            let inner = self.expand(&target, &to, path);
            path.pop();
            out.remove(Keyword::Ref.as_str());
            all.insert(0, without_ids(inner?));
        }
        if o.has(Keyword::AllOf) || !all.is_empty() {
            out.insert(Keyword::AllOf.as_str().to_owned(), Value::Array(all));
        }
        Some(Value::Object(out))
    }
}

/// Returns `s` without `$id`, `$anchor` and `$dynamicAnchor`: a copy must not take the place of the schema that
/// declares them.
fn without_ids(mut s: Value) -> Value {
    fn strip(v: &mut Value, parent: &str) {
        match v {
            Value::Object(o) => {
                for k in [Keyword::Id, Keyword::Anchor, Keyword::DynamicAnchor] {
                    o.remove(k.as_str());
                }
                o.iter_mut().filter(|(k, _)| !is_data(parent, k)).for_each(|(k, x)| strip(x, k));
            }
            Value::Array(a) => a.iter_mut().for_each(|x| strip(x, parent)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    strip(&mut s, "");
    s
}

/// Returns `p` as `serde_json` reads a pointer: each token percent-decoded and escaped once.
fn canonical(p: &Pointer) -> String {
    p.as_str().split('/').map(|t| escape_token(&unescape_token(&percent_decode(t)))).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Returns the schemas of `schemas` after [`super::cut`], and the number of diagnostics.
    fn cut(schemas: &Value) -> (Value, usize) {
        let mut root = json!({"openapi": "3.2.0", "components": {"schemas": schemas}});
        let mut diags = crate::diag::Diagnostics::default();
        super::cut(&mut root, &mut diags);
        (root["components"]["schemas"].clone(), diags.iter().count())
    }

    fn to(name: &str) -> Value {
        json!({"$ref": format!("#/components/schemas/{name}")})
    }

    /// A schema that applies another without a cycle stays as written, even an `anyOf` of one branch.
    #[test]
    fn no_cycle_is_no_change() {
        let schemas = json!({"Total": {"allOf": [to("Amount")]}, "Amount": {"anyOf": [{"type": "integer"}]}});
        assert_eq!(cut(&schemas), (schemas, 0));
    }

    /// A union group takes the meaning of its other branches once: one branch is that branch itself, and each other
    /// member refers to the first. Its annotations stay.
    #[test]
    fn a_union_group_takes_the_meaning_of_its_other_branches() {
        let int = json!({"type": "integer"});
        assert_eq!(cut(&json!({"T": {"anyOf": [to("T"), int]}})).0, json!({"T": int}));
        let group = json!({"T": {"title": "Total", "anyOf": [to("U"), int]}, "U": {"anyOf": [to("T"), int]}});
        assert_eq!(cut(&group).0, json!({"T": {"type": "integer", "title": "Total"}, "U": to("T")}));
    }

    /// A branch that applies the group inside another keyword is no union branch: the group takes its least meaning.
    /// A group of branches that only refer to each other accepts nothing.
    #[test]
    fn a_group_that_is_no_plain_union_takes_its_least_meaning() {
        let int = json!({"type": "integer"});
        assert_eq!(cut(&json!({"T": {"anyOf": [{"allOf": [to("T")]}, int]}})).0, json!({"T": {"anyOf": [int]}}));
        assert_eq!(
            cut(&json!({"T": {"anyOf": [to("U")]}, "U": {"anyOf": [to("T")]}})).0,
            json!({"T": false, "U": false})
        );
    }

    /// A copy of a schema in a least meaning leaves out the `$id`s inside it: they stay with the schema that declares
    /// them.
    #[test]
    fn a_copy_leaves_out_the_ids_inside_it() {
        let sku =
            json!({"type": "object", "properties": {"sku": {"$id": "https://shop.example.com/sku", "type": "string"}}});
        let (out, _) = cut(&json!({"T": {"anyOf": [to("U"), sku]}, "U": to("T")}));
        let copy = json!({"type": "object", "properties": {"sku": {"type": "string"}}});
        assert_eq!(out, json!({"T": {"anyOf": [sku]}, "U": {"allOf": [{"anyOf": [copy]}]}}));
    }
}
