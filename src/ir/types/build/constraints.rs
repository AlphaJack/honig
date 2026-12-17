//! The constraints of a schema: the keywords that its type does not carry, checked when a value is built.

use std::collections::BTreeSet;

use serde_json::Value;

use super::super::{Branch, Constraints, Evaluated, EvaluatedItems, Leftover, Rest};
use super::Builder;
use super::keywords::{
    Evaluation, MAX_SCHEMA_DEPTH, annotation, asserts_nothing, beside_union, checked_items, count_of, inferred_kind,
    may_be, references, required_only, scoped_keywords, struct_patterns, typed_conditional, typed_dependent_schemas,
    typed_object_keywords, typed_patterns, typeless_assertions, untyped, untyped_value_checks,
};
use super::union::{is_annotation_only, only_non_null_branch};
use crate::json;
use crate::json::{Category, Keyword, Pointer, join, pointer};
use crate::validate::v32::indexed;

impl Builder<'_> {
    /// Returns the validation keywords of the schema `s` at `at` through `$ref`s and `allOf` members. `at` names the
    /// types of its subschemas but does not key them: equal ones elsewhere are one type.
    pub(crate) fn constraints(&self, s: &Value, at: &Pointer) -> Constraints {
        self.constraints_unkeyed(s, 0, at)
    }

    /// Returns [`Builder::constraints`] of the schema at `ptr`: a `$dynamicRef` inside resolves from its resource, as
    /// it does where a `$ref` reaches the schema.
    pub(super) fn constraints_at_ptr(&self, s: &Value, ptr: &Pointer) -> Constraints {
        self.constraints_at(s, 0, ptr)
    }

    /// Puts `patternProperties` of `s` into `c`: each pattern with the type of its schema, and what
    /// `additionalProperties` accepts of the other names.
    fn queue_patterns(
        &self,
        s: &Value,
        patterns: Option<&serde_json::Map<String, Value>>,
        at: &Pointer,
        c: &mut Constraints,
    ) {
        // Without patterns and without `type`, the union of the implied shape stores the object, the check the other
        // names. With a `type`, the struct or map stores them, and a map of one pattern its names.
        let Some(patterns) = patterns else {
            if s.get("type").is_none() && s.get("patternProperties").is_none() {
                self.queue_closed(s, at, c);
            }
            return;
        };
        let under = join(at, "patternProperties");
        c.pattern_properties =
            (patterns.iter()).map(|(p, sub)| (p.clone(), self.queue_subschema(sub, join(&under, p)))).collect();
        self.queue_closed(s, at, c);
    }

    /// Puts `additionalProperties` (`false` or a schema) of `s` into `c`: the names that `s` declares, and what the
    /// other names that no pattern matches accept.
    fn queue_closed(&self, s: &Value, at: &Pointer, c: &mut Constraints) {
        let declared = s.get("properties").and_then(Value::as_object).into_iter().flat_map(serde_json::Map::keys);
        let declared = declared.cloned().collect();
        c.closed_to = match s.get("additionalProperties") {
            Some(Value::Bool(false)) => Some((declared, None)),
            Some(extra @ Value::Object(_)) => {
                let n = self.queue_named(extra, None, join(at, "additionalProperties"));
                Some((declared, Some(n)))
            }
            _ => None,
        };
    }

    /// Returns `unevaluatedProperties` of `s` as generated code checks it: what `s` evaluates, and what the other names
    /// accept. `None` for `unevaluatedProperties: true`, which accepts every name.
    fn unevaluated(&self, s: &Value, at: &Pointer) -> Option<(Evaluated, Leftover)> {
        let leftover = match s.get("unevaluatedProperties")? {
            Value::Bool(true) => return None,
            Value::Bool(false) => Leftover::Refused,
            schema @ (Value::Object(_) | Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_)) => {
                Leftover::Schema(self.queue_subschema(schema, join(at, "unevaluatedProperties")))
            }
        };
        Some((self.evaluation(s, 0, Some(at))?, leftover))
    }

    /// Returns `unevaluatedItems` of `s` as generated code checks it: what `s` evaluates of a list, and what the other
    /// items accept. `None` for `unevaluatedItems: true`, which accepts every item.
    fn unevaluated_items(&self, s: &Value, at: &Pointer) -> Option<(EvaluatedItems, Leftover)> {
        let leftover = match s.get("unevaluatedItems")? {
            Value::Bool(true) => return None,
            Value::Bool(false) => Leftover::Refused,
            schema @ (Value::Object(_) | Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_)) => {
                Leftover::Schema(self.queue_subschema(schema, join(at, "unevaluatedItems")))
            }
        };
        Some((self.evaluation(s, 0, Some(at))?, leftover))
    }

    /// Returns what `s` evaluates ([`Evaluated`] of names, [`EvaluatedItems`] of items). With `queue`, the pointer of
    /// `s`, the schema of each branch is queued for a type at its own pointer; without, nothing is. `None` when that is not known before the value is: a
    /// `dependentSchemas`, a `$dynamicRef` or a cycle of references.
    pub(super) fn evaluation<E: Evaluation>(&self, s: &Value, depth: usize, queue: Option<&Pointer>) -> Option<E> {
        if depth > MAX_SCHEMA_DEPTH {
            return None;
        }
        let o = match s {
            Value::Bool(_) => return Some(E::default()),
            Value::Object(o) => o,
            Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_) => return None,
        };
        if o.contains_key("$dynamicRef") {
            return None;
        }
        let at = |path: &[&str]| queue.map(|q| path.iter().fold(q.clone(), |p, t| join(&p, t)));
        let index = |b: &Value, path: &[&str]| at(path).map_or(0, |p| self.queue_named(b, None, p));
        let mut ev = E::own(o, depth, &|b: &Value| index(b, &["contains"]));
        // A dependent schema evaluates when its name is present: when the value decodes as `{required: [name]}`.
        for (name, d) in o.get("dependentSchemas").and_then(Value::as_object).into_iter().flatten() {
            let branch = self.evaluation(d, depth + 1, at(&["dependentSchemas", name]).as_ref())?;
            ev.branches().push((
                index(&serde_json::json!({"required": [name]}), &["dependentSchemas", name]),
                true,
                branch,
            ));
        }
        if let Some(r) = o.get("$ref").and_then(Value::as_str) {
            let p = self.doc.local_pointer(r)?;
            let target = pointer(&self.doc.root, &p)?;
            if self.reading.borrow().contains(&p) {
                return None;
            }
            self.reading.borrow_mut().push(p.clone());
            let reached = self.evaluation(target, depth + 1, queue.map(|_| &p));
            self.reading.borrow_mut().pop();
            ev.merge(reached?);
        }
        for (i, m) in json::items(o.get("allOf")) {
            ev.merge(self.evaluation(m, depth + 1, at(&["allOf", &i.to_string()]).as_ref())?);
        }
        for key in ["anyOf", "oneOf"] {
            for (i, b) in json::items(o.get(key)) {
                let path = [key, &i.to_string()];
                let branch = self.evaluation(b, depth + 1, at(&path).as_ref())?;
                ev.branches().push((index(b, &path), true, branch));
            }
        }
        if let Some(cond) = o.get("if") {
            let n = index(cond, &["if"]);
            let mut then: E = self.evaluation(cond, depth + 1, at(&["if"]).as_ref())?;
            if let Some(t) = o.get("then") {
                then.merge(self.evaluation(t, depth + 1, at(&["then"]).as_ref())?);
            }
            ev.branches().push((n, true, then));
            if let Some(e) = o.get("else") {
                let otherwise = self.evaluation(e, depth + 1, at(&["else"]).as_ref())?;
                ev.branches().push((n, false, otherwise));
            }
        }
        Some(ev)
    }

    /// Does a `$dynamicRef` in `s` resolve to a schema that depends on where evaluation came from?
    /// ([`Builder::dynamic_ref_varies`]).
    fn dynamic_refs_vary(&self, s: &Value) -> bool {
        let mut refs = vec![];
        references(s, &[Keyword::DynamicRef], &mut refs);
        refs.iter().any(|r| self.dynamic_ref_varies(r))
    }

    /// Does `$dynamicRef` `r` resolve to a schema that depends on where evaluation came from? Only when its target
    /// bookends it ([`Builder::bookend`]) and another resource that declares that `$dynamicAnchor` reaches the resource
    /// of the target: the outermost of them in scope wins. A binding site is specialized into a copy of its own, which
    /// does not reach the generic. Otherwise the reference always lands on its target, as its type does.
    pub(super) fn dynamic_ref_varies(&self, r: &str) -> bool {
        let (Some(target), Some(name)) = self.bookend(r) else { return false };
        let resource = self.dynamic.resource_of(&target);
        (self.dynamic.anchors.keys())
            .filter(|(res, n)| *n == name && *res != resource)
            .any(|(res, _)| self.reaches(res, &resource, &mut BTreeSet::new()))
    }

    /// Does the schema at `from` refer, through any chain of references, into the schema at `to`?
    fn reaches(&self, from: &Pointer, to: &Pointer, seen: &mut BTreeSet<Pointer>) -> bool {
        let mut refs = vec![];
        if let Some(s) = pointer(&self.doc.root, from) {
            references(s, &[Keyword::Ref, Keyword::DynamicRef], &mut refs);
        }
        refs.into_iter()
            .filter_map(|r| self.doc.local_pointer(r))
            .any(|p| p.starts_with(to) || (seen.insert(p.clone()) && self.reaches(&p, to, seen)))
    }

    /// Returns the index of `schema`, at `at`, in [`Builder::subschemas`], queued once.
    fn queue_subschema(&self, schema: &Value, at: Pointer) -> usize {
        self.queue_named(schema, Some(at.clone()), at)
    }

    /// Queues the item schemas of a tuple (`prefixItems`, then `items`) as subschemas.
    fn queue_tuple(&self, s: &Value, at: &Pointer) -> (Vec<usize>, Rest) {
        let prefix = s.get("prefixItems").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let at_prefix = join(at, "prefixItems");
        let prefix = (prefix.iter().enumerate())
            .map(|(i, p)| self.queue_subschema(p, join(&at_prefix, &i.to_string())))
            .collect();
        let rest = match s.get("items") {
            None | Some(Value::Bool(true)) => Rest::Any,
            Some(Value::Bool(false)) => Rest::Refused,
            Some(items) => Rest::Schema(self.queue_subschema(items, join(at, "items"))),
        };
        (prefix, rest)
    }

    /// Queues `not`, and `if` with its `then` and `else` unless a tagged union carries them, as subschemas of `c`. An
    /// `if` without either asserts nothing.
    fn queue_not_and_if(&self, s: &Value, at: &Pointer, typed_conditional: bool, c: &mut Constraints) {
        if let Some(not) = s.get("not") {
            c.not.push(self.queue_subschema(not, join(at, "not")));
        }
        let branched = s.get("then").is_some() || s.get("else").is_some();
        if let Some(cond) = s.get("if").filter(|_| !typed_conditional && branched) {
            let queue = |k: &str| s.get(k).map(|b| self.queue_subschema(b, join(at, k)));
            c.conditions.push((self.queue_subschema(cond, join(at, "if")), queue("then"), queue("else")));
        }
    }

    /// Queues the schemas that a value also decodes as: the keywords beside a union, and the members of an `allOf` that
    /// one merged type cannot represent.
    fn queue_also(&self, s: &Value, at: &Pointer, c: &mut Constraints) {
        if let Some(beside) = beside_union(s).filter(|b| !self.in_every_branch(s, b, at)) {
            c.also.push(self.queue_named(&beside, None, join(at, "common")));
        }
        // Members that one merged type cannot represent: the value also decodes as each of them.
        if self.lossy_all_of(s) {
            let at = join(at, "allOf");
            for (i, m) in json::items(s.get("allOf")) {
                c.also.push(self.queue_subschema(m, join(&at, &i.to_string())));
            }
        }
    }

    pub(super) fn constraints_at(&self, s: &Value, depth: usize, at: &Pointer) -> Constraints {
        // Keywords further down belong to the named types on the way, which carry them. Only a schema checked whole
        // loses what it cuts (`inline_scoped`).
        if depth > MAX_SCHEMA_DEPTH {
            return Constraints::default();
        }
        let mut c = Constraints::own(s);
        let (dependents, names, pattern_map) = typed_object_keywords(s, &mut c);
        // What the names that nothing evaluated accept is known before the value is.
        let unevaluated =
            s.get("unevaluatedProperties").is_some() && self.evaluation::<Evaluated>(s, 0, None).is_some();
        let unevaluated_items =
            s.get("unevaluatedItems").is_some() && self.evaluation::<EvaluatedItems>(s, 0, None).is_some();
        // `propertyNames` of any other schema: each name decodes as its type.
        let names_any =
            !names && s.get("propertyNames").is_some() && s.as_object().is_some_and(|o| may_be(o, "object"));
        let dependent_schemas = typed_dependent_schemas(s);
        // `contains` on an array type counts the items that decode as the type of its schema.
        let typed_contains = s.get("contains").is_some() && s.as_object().is_some_and(|o| may_be(o, "array"));
        // A struct that stores its patterns decodes each name as them.
        let held_patterns = struct_patterns(s).is_some();
        let patterns = (!pattern_map && !held_patterns).then(|| typed_patterns(s)).flatten();
        // `if`/`then` on one property's constants becomes a tagged union (`conditional_union`): its variants carry
        // the conditions. Only conditions that it cannot type stay a run-time check.
        let typed_conditional = typed_conditional(s);
        let conditional_key = |k: &str| {
            // An `if` that is no tagged union is a check of the types of its schemas.
            matches!(k, "if" | "then" | "else")
                || (dependents && k == "dependentRequired")
                || ((names || names_any) && k == "propertyNames")
                || (pattern_map && matches!(k, "patternProperties" | "additionalProperties"))
                || k == "not"
                || (dependent_schemas.is_some() && k == "dependentSchemas")
                || (unevaluated && k == "unevaluatedProperties")
                || (unevaluated_items && k == "unevaluatedItems")
                // On a schema whose `type` accepts no array, `contains` asserts nothing.
                || matches!(k, "contains" | "minContains" | "maxContains")
                || ((patterns.is_some() || held_patterns) && k == "patternProperties")
        };
        let conditional_member = |m: &Value| {
            typed_conditional
                && m.as_object().is_some_and(|m| m.contains_key("if") && m.keys().all(|k| conditional_key(k)))
        };
        // A `$dynamicRef` inside whose anchor several resources declare resolves in the dynamic scope from here: only
        // the run-time check of the whole schema follows it there.
        let dynamic = self.dynamic_refs_vary(s);
        // A tuple (`prefixItems`, maybe closed by `items: false`) is checked item by item ([`Constraints::tuple`]).
        let typed_tuple = !dynamic && checked_items(s);
        // Without `type`, a value of any kind or of the union of an implied shape: `required` and `format` by kind.
        if typeless_assertions(s) || s.as_object().is_some_and(|o| inferred_kind(o).is_some()) {
            scoped_keywords(s, &mut c);
        }
        let untyped = untyped(s, dynamic, &conditional_key);
        if untyped.is_empty() {
            self.queue_not_and_if(s, at, typed_conditional, &mut c);
            if let Some(sub) = s.get("contains").filter(|_| typed_contains) {
                let n = self.queue_subschema(sub, join(at, "contains"));
                let contains =
                    Some((n, count_of(s, Keyword::MinContains).unwrap_or(1), count_of(s, Keyword::MaxContains)));
                if s.get("type").is_none() { c.json_contains = contains } else { c.contains = contains }
            }
            self.queue_branch_counts(s, at, &mut c);
            self.queue_patterns(s, patterns, at, &mut c);
            if typed_tuple {
                c.tuple = Some(self.queue_tuple(s, at));
            }
            self.queue_also(s, at, &mut c);
            untyped_value_checks(s, &mut c);
            c.unevaluated = unevaluated.then(|| self.unevaluated(s, at)).flatten();
            c.unevaluated_items = unevaluated_items.then(|| self.unevaluated_items(s, at)).flatten();
            if let Some(pn) = s.get("propertyNames").filter(|_| names_any) {
                c.names_schema = Some(self.queue_subschema(pn, join(at, "propertyNames")));
            }
            for (name, sub) in dependent_schemas.into_iter().flatten() {
                let at = join(&join(at, "dependentSchemas"), name);
                c.dependent_schemas.push((name.clone(), self.queue_subschema(sub, at)));
            }
        } else {
            // No generated check covers them: a warning names the keywords that it does not check.
            self.unchecked.borrow_mut().entry(at.to_owned()).or_insert_with(|| untyped.join(", "));
        }
        for (i, m) in json::array(s, "allOf").enumerate() {
            if !conditional_member(m) {
                let member = join(&join(at, "allOf"), &i.to_string());
                c.merge(self.constraints_unkeyed(m, depth + 1, &member));
            }
        }
        self.merge_reached(s, depth, at, &mut c);
        c
    }

    /// Returns [`Builder::constraints`] of `s` at `at`, `depth` deep.
    fn constraints_unkeyed(&self, s: &Value, depth: usize, at: &Pointer) -> Constraints {
        self.unkeyed.borrow_mut().push(at.to_owned());
        let c = self.constraints_at(s, depth, at);
        self.unkeyed.borrow_mut().pop();
        c
    }

    /// Merges into `c` the keywords of what `s`, at `at`, reaches as one value: its `$ref` target, the one branch beside
    /// `null` and the constraints of its items. The items keep their pointer: their subschemas are then the ones of the
    /// type of the items, which a check compares them with.
    fn merge_reached(&self, s: &Value, depth: usize, at: &Pointer, c: &mut Constraints) {
        // One hop: a target that has keywords beside its own `$ref` (3.1) keeps them. Following the whole chain
        // would skip them.
        // A target that is being collected already is a cycle: its type carries its keywords where it recurs.
        if let Some(p) = s.get("$ref").and_then(Value::as_str).and_then(|r| self.doc.local_pointer(r))
            && let Some(target) = pointer(&self.doc.root, &p)
            && !self.reading.borrow().contains(&p)
        {
            self.reading.borrow_mut().push(p.clone());
            c.merge(self.constraints_at(target, depth + 1, &p));
            self.reading.borrow_mut().pop();
        }
        // `anyOf: [{type: integer, maximum: 10}, {type: null}]` is typed as its one other branch. So that branch's
        // keywords are the value's.
        if let [branch] = only_non_null_branch(s).as_slice() {
            let key = if s.get("oneOf").is_some() { "oneOf" } else { "anyOf" };
            let i = (s.get(key).and_then(Value::as_array))
                .and_then(|bs| bs.iter().position(|b| std::ptr::eq(b, *branch)))
                .unwrap_or_default();
            c.merge(self.constraints_unkeyed(branch, depth + 1, &join(&join(at, key), &i.to_string())));
        }
        // Beside `prefixItems`, `items` applies to the rest only: the tuple checks it.
        if c.items.is_none()
            && s.get("prefixItems").is_none()
            && let Some(items) = s.get("items")
        {
            let ic = self.constraints_at(items, depth + 1, &join(at, "items"));
            if !ic.is_empty() {
                c.items = Some(Box::new(ic));
            }
        }
    }

    /// Returns an `allOf` that one merged type cannot represent. The members merge into one struct (or the type they
    /// share) with one value per keyword. So two members that set the same keyword (two `maximum`s, two
    /// `additionalProperties`), or whose `type`s share none, would lose one of them: the whole schema is then checked
    /// at run time. A property that two members declare is the `allOf` of its schemas, which its field carries.
    /// `required` adds up, one shared `type` is kept and each member's untyped keywords are checked with it. So the
    /// usual `allOf: [$ref: Base, {type: object, properties: ...}]` and an `allOf` of `if`/`then` pairs stay typed.
    fn lossy_all_of(&self, s: &Value) -> bool {
        let Some(o) = s.as_object() else { return false };
        let Some(members) = o.get("allOf").and_then(Value::as_array) else { return false };
        let members: Vec<Value> = self
            .flat_members(members, 0)
            .iter()
            .filter_map(|m| self.deref(m).map(|(m, _)| m))
            .filter(|m| !is_annotation_only(m))
            .collect();
        let mut keys = BTreeSet::new();
        // The schema's own keywords beside `allOf` merge in too.
        let mut own = o.clone();
        own.remove("allOf");
        let all: Vec<Value> = std::iter::once(Value::Object(own)).chain(members.iter().cloned()).collect();
        let has = |m: &Value, ks: &[&str]| ks.iter().any(|k| m.get(*k).is_some());
        // `additionalProperties` sees only the names of its own schema, and `items` only its own `prefixItems`: a
        // merged type would extend them to those of the others.
        let lone = |ks: &[&str], others: &[&str]| {
            all.iter()
                .enumerate()
                .any(|(i, m)| has(m, ks) && all.iter().enumerate().any(|(j, n)| i != j && has(n, others)))
        };
        if lone(&["additionalProperties"], &["properties", "patternProperties", "additionalProperties"])
            || lone(&["items", "prefixItems"], &["items", "prefixItems"])
        {
            return true;
        }
        for m in &all {
            let Some(mo) = m.as_object() else { continue };
            for k in mo.keys() {
                // A member's untyped keywords (`if`, `not`) are checked whole with that member already. A property
                // that two members declare merges into the `allOf` of its schemas: its field carries both.
                let lossless = matches!(k.as_str(), "type" | "required" | "allOf" | "$ref" | "properties")
                    || Keyword::of(k).is_some_and(|k| k.is(Category::Untyped))
                    || annotation(k);
                if !lossless && !keys.insert(k.clone()) {
                    return true;
                }
            }
        }
        members.iter().any(|m| m.get("type").is_some()) && self.narrowed_types(&members).is_none()
    }

    /// Returns a `oneOf` or `anyOf` that its union type cannot judge alone: a branch without one `type` of its own, two
    /// `oneOf` branches of one type (it means exactly one) or keywords beside the union (`type: string` next to
    /// `anyOf`). Branches of distinct types (`integer` or `string`) are judged by their variant. A discriminator does
    /// not change this (3.2: it "MUST NOT change the validation outcome").
    fn loose_union(&self, s: &Value) -> bool {
        let Some(o) = s.as_object() else { return false };
        let Some(branches) = ["oneOf", "anyOf"].iter().find_map(|k| o.get(*k)?.as_array().filter(|a| !a.is_empty()))
        else {
            return false;
        };
        // The tag picks the one branch a value can match, and that variant checks the rest.
        if self.pins_every_tag(o, branches) {
            return false;
        }
        // `anyOf` asks for one branch at least: decoding checks every keyword of a branch, so the first branch that
        // decodes proves it, whatever types the branches share. `oneOf` asks for exactly one: its untagged union
        // decodes every branch and counts. A discriminator that does
        // not pin each branch picks one by its tag and would not count, so the whole schema is checked then.
        let one_of = o.contains_key("oneOf");
        // A branch that asserts nothing accepts any value: an `anyOf` with one is true for every value, which its
        // variant of any value decodes.
        if !one_of && branches.iter().any(asserts_nothing) {
            return false;
        }
        // Two branches of one type under a discriminator that picks one: `counted_one_of` counts the branches.
        branches.iter().any(|b| self.deref(b).is_none_or(|(b, _)| b.get("type").and_then(Value::as_str).is_none()))
    }

    /// Queues the branches of a union that its type cannot judge alone as subschemas of `c`: those of a `oneOf` that a
    /// value must decode as exactly one of ([`Builder::counted_one_of`] or [`Builder::loose_union`]), and those of a
    /// loose `anyOf`, one of which at least.
    fn queue_branch_counts(&self, s: &Value, at: &Pointer, c: &mut Constraints) {
        let loose = self.loose_union(s);
        let one_of = self.counted_one_of(s).or_else(|| s.get("oneOf").and_then(Value::as_array).filter(|_| loose));
        let any_of = s.get("anyOf").and_then(Value::as_array).filter(|_| loose);
        // A branch that only lists `required` checks the names of the value: no type of its own decodes it.
        let branch = |key: &str, i: usize, branch: &Value| match required_only(branch) {
            Some(names) => Branch::Required(names),
            None => Branch::Schema(self.queue_subschema(branch, join(&join(at, key), &i.to_string()))),
        };
        c.one_of.extend(indexed(one_of.map(Vec::as_slice)).map(|(i, b)| branch("oneOf", i, b)));
        c.any_of.extend(indexed(any_of.map(Vec::as_slice)).map(|(i, b)| branch("anyOf", i, b)));
    }

    /// Returns the branches of a `oneOf` whose discriminator picks one branch by its tag, while two branches share a
    /// type: a value may then match more than one. Its check counts the branches that the value decodes as.
    pub(super) fn counted_one_of<'s>(&self, s: &'s Value) -> Option<&'s Vec<Value>> {
        let o = s.as_object()?;
        let branches = o.get("oneOf")?.as_array().filter(|_| o.contains_key("discriminator"))?;
        if self.pins_every_tag(o, branches) {
            return None;
        }
        let mut types = BTreeSet::new();
        let shared = branches.iter().any(|b| {
            let t = self.deref(b).and_then(|(b, _)| b.get("type").and_then(Value::as_str).map(str::to_owned));
            t.is_some_and(|t| !types.insert(t))
        });
        (shared && !self.loose_union(s)).then_some(branches)
    }

    /// Does every branch of the union `o` fix its discriminating property to a value of its own? The tag then picks the
    /// one branch that a value can match.
    fn pins_every_tag(&self, o: &serde_json::Map<String, Value>, branches: &[Value]) -> bool {
        let tag = o.get("discriminator").and_then(|d| d.get("propertyName")).and_then(Value::as_str);
        tag.is_some_and(|prop| branches.iter().all(|b| self.pins_tag(b, prop, 0)))
    }

    /// Does `branch` (through `$ref`s and `allOf` members) fix `prop` with `const` or a one-value `enum`?
    fn pins_tag(&self, branch: &Value, prop: &str, depth: usize) -> bool {
        if depth > MAX_SCHEMA_DEPTH {
            return false;
        }
        let Some((b, _)) = self.deref(branch) else { return false };
        let own = b.get("properties").and_then(|p| p.get(prop)).is_some_and(json::fixes_one_value);
        own || json::array(&b, "allOf").any(|m| self.pins_tag(m, prop, depth + 1))
    }
}
