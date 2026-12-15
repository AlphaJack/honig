//! Objects, `allOf` and unions as the `Builder` builds them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::super::rewrite::FALLBACK;
use super::super::{
    Access, Constraints, EnumValue, Field, Int, JsonKind, Kind, Leaf, Struct, Ty, TypeDef, Union, UnionMode, Variant,
};
use super::Builder;
use super::keywords::{
    MAX_SCHEMA_DEPTH, annotation, both, dependent_names, property_examples, regex, struct_patterns, type_set,
    union_keyword, value_kind,
};
use crate::ir::names::{Name, reserved, shortest_first, unique, unique_sorted};
use crate::json;
use crate::json::{escape_token, join, pointer};

impl Builder<'_> {
    pub(super) fn object(&mut self, o: &serde_json::Map<String, Value>, ptr: &str, name: &Name) -> Struct {
        let required: BTreeSet<&str> = json::array(o, "required").filter_map(Value::as_str).collect();
        let dependent = dependent_names(o);
        let mut taken = BTreeSet::new();
        let mut fields = vec![];
        if let Some(Value::Object(props)) = o.get("properties") {
            let patterns = struct_patterns(&Value::Object(o.clone())).cloned().unwrap_or_default();
            for (wire, prop) in props {
                let fptr = join(&join(ptr, "properties"), wire);
                // A declared name that a pattern matches meets that pattern's schema too.
                let matched: Vec<&Value> = patterns
                    .iter()
                    .filter(|(p, _)| regex(p).is_some_and(|re| re.is_match(wire) == Ok(true)))
                    .map(|(_, x)| x)
                    .collect();
                let both = (!matched.is_empty())
                    .then(|| serde_json::json!({"allOf": std::iter::once(prop).chain(matched).collect::<Vec<_>>()}));
                let prop = both.as_ref().unwrap_or(prop);
                let ty = self.ty(prop, &fptr, &name.and(&Name::new(wire)));
                let read_only = prop.get("readOnly") == Some(&Value::Bool(true));
                let write_only = prop.get("writeOnly") == Some(&Value::Bool(true));
                let read_write = read_only || write_only;
                // A default makes an optional field always present. Whether it decodes as `ty` is known once
                // every component is filled: `finish` checks it.
                // A count of the properties sees the ones sent: a default filled in would count one that was not.
                let counted = o.contains_key("minProperties") || o.contains_key("maxProperties");
                let default = prop.get("default").cloned().filter(|_| {
                    !required.contains(wire.as_str()) && !read_write && !dependent.contains(wire.as_str()) && !counted
                });
                fields.push(Field {
                    name: Name::new(wire),
                    wire: wire.clone(),
                    ty,
                    // readOnly/writeOnly fields are absent in one direction.
                    required: (required.contains(wire.as_str()) && !read_write) || default.is_some(),
                    doc: doc_of(prop),
                    xml: self.xml_hint(prop),
                    constraints: self.constraints(prop, &fptr),
                    deprecated: prop.get("deprecated") == Some(&Value::Bool(true)),
                    access: match (read_only, write_only) {
                        (true, false) => Access::ReadOnly,
                        (false, true) => Access::WriteOnly,
                        // Both or neither: the property travels both ways.
                        (true, true) | (false, false) => Access::ReadWrite,
                    },
                    spec_required: required.contains(wire.as_str()),
                    examples: property_examples(prop, &fptr),
                    default,
                    null_as_absent: self.from_v20 && !required.contains(wire.as_str()),
                });
            }
        }
        let wires = fields.iter().map(|f| (f.name.clone(), (f.wire.len(), f.wire.clone()))).collect();
        for (f, n) in fields.iter_mut().zip(unique_sorted(wires, &mut taken)) {
            f.name = n;
        }
        self.warn_xml_item_collisions(&fields, ptr);
        // Unknown keys of an open object land in `extra`. So a proxy or a
        // load-modify-store cycle keeps them.
        let additional = match o.get("additionalProperties") {
            Some(ap @ Value::Object(m)) if !m.is_empty() && !o.contains_key("patternProperties") => {
                Some(self.ty(ap, &join(ptr, "additionalProperties"), &name.and(&Name::new("Value"))))
            }
            // A name that `patternProperties` matches is not additional, so its value need not fit
            // `additionalProperties`: the map stores any value and the run-time check judges each by its name.
            Some(Value::Bool(true) | Value::Object(_)) => Some(Ty::Leaf(Leaf::Any)),
            None if self.keep_unknown => Some(Ty::Leaf(Leaf::Any)),
            _ => None,
        };
        // `additionalProperties: false` (JSON Schema 2020-12 section 10.3.2.3). An
        // undeclared property is refused. `patternProperties` and
        // `unevaluatedProperties` admit more names, which their checks judge. A readOnly / writeOnly property is
        // declared even where its split type leaves it out. So such structs stay open too.
        // `patternProperties`, `unevaluatedProperties` and `propertyNames` judge the names a struct does not declare.
        // Their checks see the value as it re-encodes, so those names must survive decoding.
        // A dependent keyword that uses a name the struct does not declare looks for that name. With
        // `additionalProperties: false` that name is refused anyway: the struct stays closed.
        let undeclared_dependent = o.get("additionalProperties") != Some(&Value::Bool(false))
            && dependent_names(o)
                .into_iter()
                .any(|k| !o.get("properties").and_then(Value::as_object).is_some_and(|p| p.contains_key(k)));
        let additional = additional.or_else(|| {
            (["patternProperties", "unevaluatedProperties", "propertyNames"].iter().any(|k| o.contains_key(*k))
                || undeclared_dependent)
                .then_some(Ty::Leaf(Leaf::Any))
        });
        if let Some(held) = struct_patterns(&Value::Object(o.clone())).cloned() {
            return self.patterned(o, &held, fields, ptr, name);
        }
        let closed = o.get("additionalProperties") == Some(&Value::Bool(false))
            && !o.contains_key("patternProperties")
            && !o.contains_key("unevaluatedProperties")
            && fields.iter().all(|f| f.access == Access::ReadWrite);
        Struct { fields, additional, closed, patterns: vec![], additional_constraints: Box::default() }
    }

    /// Returns the struct of `o` with `fields` that stores its `patternProperties` `held` ([`struct_patterns`]): a map
    /// per pattern, and the names that none matches as `additionalProperties` says.
    pub(super) fn patterned(
        &mut self,
        o: &serde_json::Map<String, Value>,
        held: &serde_json::Map<String, Value>,
        fields: Vec<Field>,
        ptr: &str,
        name: &Name,
    ) -> Struct {
        // In the order of the pattern text: a reorder of the description renames no map.
        let mut held: Vec<_> = held.iter().collect();
        held.sort_unstable_by_key(|(p, _)| *p);
        let patterns = (held.into_iter().enumerate())
            .map(|(i, (p, x))| {
                let at = join(&join(ptr, "patternProperties"), p);
                let ty = self.ty(x, &at, &name.and(&Name::new(&format!("pattern {}", i + 1))));
                (p.clone(), ty, self.constraints(x, &at))
            })
            .collect();
        let (additional, additional_constraints) = match o.get("additionalProperties") {
            Some(Value::Bool(false)) => (None, Box::default()),
            Some(extra @ Value::Object(_)) => (
                Some(self.ty(extra, &join(ptr, "additionalProperties"), &name.and(&Name::new("Value")))),
                Box::new(self.constraints(extra, &join(ptr, "additionalProperties"))),
            ),
            _ => (Some(Ty::Leaf(Leaf::Any)), Box::default()),
        };
        let closed = additional.is_none();
        Struct { fields, additional, closed, patterns, additional_constraints }
    }

    /// Returns the `oneOf` that `allOf: [{oneOf: [A, B]}, C]` means: `oneOf: [allOf: [A, C], allOf: [B, C]]`. Each
    /// value is one branch and also the rest. Merging the members into one struct would lose the union. The union may
    /// sit in a nested `allOf` member. Each branch is titled after its `$ref` or its one property, so the variant keeps
    /// that name. A discriminator stays: [`branch_ref`] finds a branch's target inside its `allOf`.
    pub(super) fn distributed_all_of(&self, o: &serde_json::Map<String, Value>, _ptr: &str) -> Option<Value> {
        let members = self.flat_members(o.get("allOf").and_then(Value::as_array)?, 0);
        let (i, key, union) = members.iter().enumerate().find_map(|(i, m)| {
            let (r, at) = self.deref(m)?;
            let key = ["oneOf", "anyOf"].into_iter().find(|k| r.get(*k).is_some_and(Value::is_array))?;
            // A union that is one of its own branches would spread without end: it stays an `allOf`.
            (!self.branches_reach(&r, &at, 0)).then_some((i, key, r))
        })?;
        let mut rest: Vec<Value> =
            members.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, m)| m.clone()).collect();
        // The schema's own object keywords beside `allOf` apply to every branch too.
        rest.extend(own_object_keywords(Some(o)));
        let branches: Vec<Value> = union
            .get(key)
            .and_then(Value::as_array)?
            .iter()
            .map(|b| {
                if is_null_branch(b) {
                    return b.clone();
                }
                let mut all = vec![b.clone()];
                all.extend(rest.iter().cloned());
                let mut branch = serde_json::Map::from_iter([("allOf".to_owned(), Value::Array(all))]);
                let title = b
                    .get("$ref")
                    .and_then(Value::as_str)
                    .map(|r| self.ref_name(r))
                    .or_else(|| b.get("title").and_then(Value::as_str).map(str::to_owned))
                    .or_else(|| branch_hint(b));
                if let Some(t) = title {
                    branch.insert("title".to_owned(), Value::String(t));
                }
                Value::Object(branch)
            })
            .collect();
        let mut out = serde_json::Map::from_iter([(key.to_owned(), Value::Array(branches))]);
        if let Some(d) = o.get("description").or_else(|| union.get("description")) {
            out.insert("description".to_owned(), d.clone());
        }
        if let Some(d) = union.get("discriminator") {
            out.insert("discriminator".to_owned(), d.clone());
        }
        Some(Value::Object(out))
    }

    /// Does a branch of the union `u`, or a branch of a union that a branch is, lead back to the schema at `to`?
    fn branches_reach(&self, u: &Value, to: &str, depth: usize) -> bool {
        depth < super::keywords::MAX_ALIAS_HOPS
            && ["oneOf", "anyOf"].iter().filter_map(|k| u.get(*k).and_then(Value::as_array)).flatten().any(|b| {
                self.deref(b).is_some_and(|(target, at)| {
                    !at.is_empty() && (at == to || self.branches_reach(&target, to, depth + 1))
                })
            })
    }

    /// Returns the members of an `allOf` with the members of a nested pure `allOf` lifted out. Such a member's own
    /// object keywords stay as a member of their own. A member that is a union stays whole.
    pub(super) fn flat_members(&self, members: &[Value], depth: usize) -> Vec<Value> {
        let mut out = vec![];
        for m in members {
            let resolved = self.deref(m).map(|(r, _)| r);
            let nested = resolved
                .as_ref()
                .filter(|r| depth < MAX_SCHEMA_DEPTH && r.get("oneOf").is_none() && r.get("anyOf").is_none());
            match nested.and_then(|r| r.get("allOf").and_then(Value::as_array).map(|a| (r, a))) {
                Some((r, inner)) => {
                    if let Some(own) = own_object_keywords(r.as_object()) {
                        out.push(own);
                    }
                    out.extend(self.flat_members(inner, depth + 1));
                }
                None => out.push(m.clone()),
            }
        }
        out
    }

    /// Returns [`Self::queue_subschema`] of a schema that `named` names: one that the description does not write as it
    /// is, such as the keywords beside a union, gets its name from the place that it comes from.
    pub(super) fn queue_named(&self, schema: &Value, at: Option<String>, named: String) -> usize {
        let unkeyed = at.as_deref().is_some_and(|a| self.unkeyed.borrow().iter().any(|u| a.starts_with(u.as_str())));
        let at = if unkeyed { None } else { at };
        let mut subschemas = self.subschemas.borrow_mut();
        let n = subschemas.len();
        let i = *self.subschema_index.borrow_mut().entry((at.clone(), schema.to_string())).or_insert(n);
        if i == n {
            subschemas.push((schema.clone(), at, named));
        } else if let Some(queued) = subschemas.get_mut(i) {
            // One schema queued from several places is named after the shortest of their pointers, then the first in
            // order, whichever came first.
            queued.2 = std::cmp::min_by_key(std::mem::take(&mut queued.2), named, |n| shortest_first(n));
        }
        i
    }

    /// Returns whether each branch of the union in `s` takes in the keywords `beside` it: they are object keywords that
    /// [`Self::sibling_union`] distributes. Then every value that the type decodes meets them already.
    pub(super) fn in_every_branch(&self, s: &Value, beside: &Value, at: &str) -> bool {
        beside.as_object().is_some_and(|b| b.keys().all(|k| distributed_keyword(k)))
            && s.as_object().and_then(|o| self.sibling_union(o, at)).is_some()
    }

    /// Returns the name of the type of the subschema at `at`: the nearest type that holds it, then the keywords on the
    /// way, without `properties` (`OrderNot`, `OrderAnyOf1`, `OrderItemsNot`). `Not` when no type holds it.
    ///
    /// A member of `allOf`, `anyOf` or `oneOf` is numbered by the sorted text of its schema, so a reorder of the
    /// members renames none of them.
    pub(super) fn subschema_name(&self, at: &str) -> Name {
        let mut owner = at;
        while !owner.is_empty() {
            if let Some(id) = self.by_ptr.get(owner) {
                let rest = at.get(owner.len()..).unwrap_or_default();
                let (mut ptr, mut words) = (owner.to_owned(), vec![]);
                for token in rest.split('/').filter(|t| !t.is_empty()) {
                    let rank = token.parse().ok().and_then(|i| self.member_rank(&ptr, i));
                    if token != "properties" {
                        words.push(rank.map_or_else(|| json::unescape_token(token), |r| r.to_string()));
                    }
                    ptr = join(&ptr, token);
                }
                return self.defs[id.0].name.and(&Name::new(&words.join(" ")));
            }
            owner = owner.rsplit_once('/').map_or("", |(up, _)| up);
        }
        Name::new("Not")
    }

    /// Returns the pointer in the document of `at`, a pointer that may pass through the `allOf: [{$ref}, rest]` that
    /// a `$ref` with siblings is read as: its `allOf/1` is the object that holds the `$ref`.
    fn written(&self, at: &str) -> String {
        let mut out = String::new();
        let mut tokens = at.split('/').skip(1).peekable();
        while let Some(token) = tokens.next() {
            let holds_ref = pointer(&self.doc.root, &out).and_then(|v| v.get("$ref")).is_some();
            if token == "allOf" && holds_ref && tokens.peek() == Some(&"1") {
                tokens.next();
                continue;
            }
            out.push('/');
            out.push_str(token);
        }
        out
    }

    /// Returns the rank of member `i` of the `allOf`, `anyOf` or `oneOf` at `at` by the text of its schema: the count of
    /// members whose text sorts before it. Twins keep their order. `None` when `at` is no such list.
    fn member_rank(&self, at: &str, i: usize) -> Option<usize> {
        let (_, key) = at.rsplit_once('/')?;
        if !matches!(key, "allOf" | "anyOf" | "oneOf") {
            return None;
        }
        let list = pointer(&self.doc.root, at).or_else(|| pointer(&self.doc.root, &self.written(at)))?;
        let texts: Vec<String> = list.as_array()?.iter().map(json::sorted_text).collect();
        let own = texts.get(i)?;
        Some(texts.iter().enumerate().filter(|(j, t)| *t < own || (*t == own && *j < i)).count())
    }

    /// Returns the `allOf` that `{properties: {name}, required: [name], oneOf: [A, B]}` means: `allOf: [{properties,
    /// required}, {oneOf}]`. The properties beside the union apply to each branch. Typing the union alone would lose
    /// them.
    pub(super) fn sibling_union(&self, o: &serde_json::Map<String, Value>, ptr: &str) -> Option<Value> {
        let key = union_keyword(o)?;
        let own = own_object_keywords(Some(o))?;
        let mut union = serde_json::Map::from_iter([(key.to_owned(), o[key].clone())]);
        if let Some(d) = o.get("discriminator") {
            union.insert("discriminator".to_owned(), d.clone());
        }
        let mut members = vec![own, Value::Object(union)];
        members.extend(json::array(o, "allOf").cloned());
        let mut wrapped = serde_json::Map::from_iter([("allOf".to_owned(), Value::Array(members))]);
        if let Some(d) = o.get("description") {
            wrapped.insert("description".to_owned(), d.clone());
        }
        self.distributed_all_of(&wrapped, ptr)
    }

    /// Returns `allOf`: merge every member into one struct.
    pub(super) fn all_of(&mut self, o: &serde_json::Map<String, Value>, ptr: &str, name: &Name) -> Option<Kind> {
        // Members that only annotate (`{description: ...}`) add nothing to the type.
        let members: Vec<Value> =
            o.get("allOf").and_then(Value::as_array)?.iter().filter(|m| !is_annotation_only(m)).cloned().collect();
        if members.is_empty() {
            return Some(Kind::Alias(Ty::Leaf(Leaf::Any)));
        }
        let own_props = json::object(o, "properties").is_some_and(|p| !p.is_empty());
        if members.len() == 1 && !own_props && !o.contains_key("oneOf") && !o.contains_key("anyOf") {
            return Some(Kind::Alias(self.ty(&members[0], &format!("{ptr}/allOf/0"), name)));
        }
        // Merge every member into one flat struct instead of reusing a `$ref`
        // member through `#[serde(flatten)]`: flatten breaks
        // `deny_unknown_fields` and buffers the input.
        let mut merged = serde_json::Map::new();
        let mut props = serde_json::Map::new();
        let mut required: BTreeSet<String> = BTreeSet::new();
        let mut additional = None;
        // A member's `patternProperties` or `unevaluatedProperties` judges undeclared names at run time.
        let mut judged = o.contains_key("patternProperties") || o.contains_key("unevaluatedProperties");
        let mut object_like = own_props;
        let mut stack: Vec<(Value, String)> =
            members.iter().enumerate().rev().map(|(i, m)| (m.clone(), format!("{ptr}/allOf/{i}"))).collect();
        let mut seen = BTreeSet::new();
        while let Some((m, mptr)) = stack.pop() {
            let Some((m, target)) = self.deref(&m) else { continue };
            let base_ptr = if target.is_empty() { mptr } else { target };
            if !seen.insert(base_ptr.clone()) {
                continue;
            }
            let Some(mo) = m.as_object() else { continue };
            if let Some(Value::Array(nested)) = mo.get("allOf") {
                for (i, n) in nested.iter().enumerate().rev() {
                    stack.push((n.clone(), format!("{base_ptr}/allOf/{i}")));
                }
            }
            if let Some(Value::Object(p)) = mo.get("properties") {
                object_like = true;
                // Refs in OpenAPI are document-absolute. So values copy safely.
                for (k, v) in p {
                    both(&mut props, k, v);
                }
            }
            if let Some(Value::Array(r)) = mo.get("required") {
                required.extend(json::strs(r).map(String::from));
            }
            if let Some(ap) = mo.get("additionalProperties") {
                additional = Some(stored_additional(mo, ap));
            }
            judged |= mo.contains_key("patternProperties") || mo.contains_key("unevaluatedProperties");
        }
        if let Some(Value::Object(p)) = o.get("properties") {
            for (k, v) in p {
                both(&mut props, k, v);
            }
        }
        if let Some(Value::Array(r)) = o.get("required") {
            required.extend(json::strs(r).map(String::from));
        }
        // The schema's own `additionalProperties` wins over its members'.
        if let Some(ap) = o.get("additionalProperties") {
            additional = Some(stored_additional(o, ap));
        }
        if !object_like {
            // allOf of non-objects such as [$ref: SomeEnum, {description}]. The first member with the `type` that
            // every member allows. 3.2 "Parsing and Serializing": `allOf: [{type: [string, number]}, {type:
            // string}]` is a string, never a number.
            let first = &members[0];
            let narrowed = self.narrowed_types(&members).and_then(|types| {
                let (f, _) = self.deref(first)?;
                let mut own = f.as_object()?.clone();
                let wide = own.get("type").and_then(Value::as_array).is_some_and(|ts| ts.len() > types.len());
                own.insert("type".into(), types_value(&types));
                wide.then_some(Value::Object(own))
            });
            return Some(Kind::Alias(self.ty(narrowed.as_ref().unwrap_or(first), &format!("{ptr}/allOf/0"), name)));
        }
        merged.insert("type".into(), "object".into());
        merged.insert("properties".into(), Value::Object(props));
        merged.insert("required".into(), Value::Array(required.into_iter().map(Value::String).collect()));
        if let Some(ap) = additional {
            merged.insert("additionalProperties".into(), ap);
        }
        if judged {
            // Kept for `object`: the struct stores undeclared names for the run-time check to judge.
            merged.insert("unevaluatedProperties".into(), Value::Bool(true));
        }
        Some(Kind::Struct(self.object(&merged, ptr, name)))
    }

    /// Returns the `type` names that every `allOf` member allows (members without `type` allow all). This applies when
    /// a member declares one and some type is left.
    pub(super) fn narrowed_types(&self, members: &[Value]) -> Option<Vec<String>> {
        let mut out: Option<Vec<String>> = None;
        for m in members {
            let Some((m, _)) = self.deref(m) else { continue };
            let Some(o) = m.as_object().filter(|o| o.contains_key("type")) else { continue };
            let (mut ts, null) = type_set(o);
            if null && !ts.iter().any(|t| t == "null") {
                ts.push("null".into());
            }
            out = Some(match out {
                None => ts,
                Some(prev) => prev.into_iter().filter(|t| ts.contains(t)).collect(),
            });
        }
        out.filter(|ts| !ts.is_empty())
    }

    /// Converts `oneOf` / `anyOf` to a union, an `Option` or the single branch.
    pub(super) fn union(&mut self, o: &serde_json::Map<String, Value>, ptr: &str, name: &Name) -> Option<Kind> {
        let key = if o.contains_key("oneOf") { "oneOf" } else { "anyOf" };
        let branches = o.get(key).and_then(Value::as_array)?.clone();
        let mut variants: Vec<(Value, String)> = vec![];
        for (i, b) in branches.iter().enumerate() {
            let is_null = is_null_branch(b);
            if !is_null {
                variants.push((b.clone(), format!("{ptr}/{key}/{i}")));
            }
        }
        if variants.is_empty() {
            return Some(Kind::Alias(Ty::Leaf(Leaf::Unit)));
        }
        if variants.len() == 1 {
            let (b, bptr) = &variants[0];
            return Some(Kind::Alias(self.ty(b, bptr, name)));
        }
        let texts: Vec<String> = variants.iter().map(|(b, _)| json::sorted_text(b)).collect();
        let ranks = text_ranks(&texts);
        let rank = |i: usize| ranks.get(&i).copied().unwrap_or(i);
        let first = self.defs.len();
        let mut named = vec![];
        for (i, (b, bptr)) in variants.iter().enumerate() {
            // `null` is the `Other` fallback of the union and not the payload of a variant.
            // An inline branch with a `title` gets its type name from it. Others are numbered.
            let branch =
                b.get("title").and_then(Value::as_str).map_or_else(|| format!("Variant{}", rank(i)), str::to_owned);
            let ty = self.ty(b, bptr, &name.and(&Name::new(&branch))).non_null().clone();
            let vname = match b.get("$ref").and_then(Value::as_str) {
                Some(r) => Some(Name::new(&self.ref_name(r))),
                None => b.get("title").and_then(Value::as_str).map_or_else(
                    || {
                        if let Ty::Named(id) = &ty {
                            // An inline branch's type is named after the union: the variant keeps the rest.
                            let own = &self.defs[id.0].name;
                            (own != name).then(|| own.after(name).unwrap_or_else(|| own.clone()))
                        } else if let Ty::Leaf(Leaf::Format(f)) = &ty {
                            Some(Name::new(f.name()))
                        } else {
                            Some(Name::new(kind_name(&ty)))
                        }
                    },
                    |t| Some(Name::new(t)),
                ),
            };
            let vname = vname.filter(|n| !n.is("other")).unwrap_or_else(|| Name::new(&format!("Variant{}", rank(i))));
            let constraints =
                if matches!(ty, Ty::Named(_)) { Constraints::default() } else { self.constraints(b, bptr) };
            named.push((vname, ty, constraints, texts.get(i).cloned().unwrap_or_default()));
        }
        // Several array branches are told apart by what they contain (`NumberArray`, `DocumentArray`) and not as
        // `Array`, `Array2`. One alone stays `Array`.
        if named.iter().filter(|(n, ..)| n.is("array")).count() > 1 {
            for (n, ty, ..) in &mut named {
                if n.is("array") {
                    *n = Name::new(&self.array_name(ty));
                }
            }
        }
        let names =
            unique_sorted(named.iter().map(|(n, .., text)| (n.clone(), text.clone())).collect(), &mut BTreeSet::new());
        let mut out: Vec<Variant> = named
            .into_iter()
            .zip(names)
            .map(|((_, ty, constraints, _), name)| Variant { name, ty, tags: vec![], constraints })
            .collect();
        // A branch that any value passes (`{$comment: ...}` or the RFC 2557 example of 3.2) is what `Other` already
        // stores. Next to typed branches it would be a second catch-all that cannot be told apart.
        let any = Ty::Leaf(Leaf::Any);
        let open = out.iter().any(|v| v.ty != any) && out.iter().any(|v| v.ty == any);
        if open {
            (variants, out) = variants.into_iter().zip(out).filter(|(_, v)| v.ty != any).unzip();
        }
        strip_common_prefix(&mut out);
        let mut mode = self.union_mode(o, &variants, &mut out);
        if key == "anyOf" && mode == UnionMode::Untagged && !open && crate::validate::overlap::ties(self.doc, &branches)
        {
            mode = UnionMode::Every;
        }
        let fallback = match mode {
            UnionMode::Tagged { default, .. } => default.filter(|i| out[*i].tags.is_empty()),
            UnionMode::ByKind | UnionMode::Untagged | UnionMode::Every => None,
        };
        let hints: Vec<Option<String>> = variants.iter().map(|(b, _)| branch_hint(b)).collect();
        self.name_by_tag(&mut out, name, fallback, &hints);
        self.name_by_kind(&mut out, name, first);
        Some(Kind::Union(Union { variants: out, mode, open, rest: false, exclusive: key == "oneOf" }))
    }

    /// Returns what an array branch contains as the name of its variant: `NumberArray` for numbers, `NumberArrayArray`
    /// for arrays of them and `DocumentArray` for a named type.
    pub(super) fn array_name(&self, ty: &Ty) -> String {
        if let Ty::Vec(t) | Ty::Array(t, _) = ty {
            format!("{}_array", self.array_name(t))
        } else if let Ty::Option(t) | Ty::Indirect(t) = ty {
            self.array_name(t)
        } else if let Ty::Named(id) = ty {
            self.defs[id.0].name.words().join("_")
        } else if let Ty::Leaf(Leaf::Format(f)) = ty {
            f.name().to_owned()
        } else {
            kind_name(ty).to_owned()
        }
    }

    /// Names the variants still named `VariantN` after their tags (`Email`,
    /// `EmailOrSms` or `Else` for the fallback of a conditional union). Their
    /// inline type does too (`NotifyEmail`).
    pub(super) fn name_by_tag(
        &mut self,
        out: &mut [Variant],
        parent: &Name,
        fallback: Option<usize>,
        hints: &[Option<String>],
    ) {
        let mut taken: BTreeSet<String> = out.iter().map(|v| v.name.key()).collect();
        for (i, v) in out.iter_mut().enumerate() {
            let generic = v.name.is_numbered("variant");
            let new = if Some(i) == fallback {
                Name::new("Else")
            } else if v.tags.is_empty() {
                match hints.get(i).cloned().flatten() {
                    Some(h) => Name::new(&h),
                    None => continue,
                }
            } else {
                Name::new(&v.tags.join(" or "))
            };
            if !generic || new.is("other") || taken.contains(&new.key()) {
                continue;
            }
            taken.remove(&v.name.key());
            taken.insert(new.key());
            self.rename_variant(parent, v, new);
        }
    }

    /// Names the variants that neither a title, a tag nor a hint named after their JSON kind and their rank among
    /// the branches of that kind: `Object1`, `Object2`, `String1`. The rank follows the schema text, so a reorder
    /// renames nothing.
    pub(super) fn name_by_kind(&mut self, out: &mut [Variant], parent: &Name, first: usize) {
        let mut taken: BTreeSet<String> = out.iter().map(|v| v.name.key()).collect();
        let mut left: Vec<usize> = (0..out.len()).filter(|i| out[*i].name.is_numbered("variant")).collect();
        left.sort_by_key(|i| out[*i].name.words()[0].trim_start_matches("variant").parse::<usize>().ok());
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        // The old word of each variant to its old and its new name.
        let mut renames: BTreeMap<String, (Name, Name)> = BTreeMap::new();
        for i in left {
            let kind = match self.space_kind(&out[i].ty) {
                JsonKind::Null => "Null",
                JsonKind::Bool => "Bool",
                JsonKind::Integer => "Integer",
                JsonKind::Number => "Number",
                JsonKind::String => "String",
                JsonKind::Array => "Array",
                JsonKind::Object => "Object",
                JsonKind::Any => "Value",
            };
            let new = loop {
                let count = counts.entry(kind).or_default();
                *count += 1;
                let new = Name::new(&format!("{kind}{count}"));
                if !taken.contains(&new.key()) {
                    break new;
                }
            };
            taken.insert(new.key());
            let old = std::mem::replace(&mut out[i].name, new.clone());
            renames.insert(old.words()[0].clone(), (old, new));
        }
        if renames.is_empty() {
            return;
        }
        // One pass over the types that the branches of this union created: each variant's type and the types nested
        // in it share its old prefix.
        for d in first..self.defs.len() {
            let Some(rest) = self.defs[d].name.after(parent) else { continue };
            let Some((old, new)) = renames.get(&rest.words()[0]) else { continue };
            let renamed = rest.after(old).map_or_else(|| parent.and(new), |nested| parent.and(new).and(&nested));
            self.defs[d].name = unique(renamed, &mut self.names);
        }
    }

    /// Renames `v` to `new`, with its type and the types nested in it: they share its old prefix.
    fn rename_variant(&mut self, parent: &Name, v: &mut Variant, new: Name) {
        // The variant's type and the types nested in it share its old prefix.
        let (from, to) = (parent.and(&v.name), parent.and(&new));
        for d in 0..self.defs.len() {
            let own = &self.defs[d].name;
            let renamed = if *own == from {
                Some(to.clone())
            } else {
                own.after(&from)
                    .filter(|rest| !rest.words()[0].starts_with(|c: char| c.is_ascii_digit()))
                    .map(|rest| to.and(&rest))
            };
            if let Some(renamed) = renamed {
                self.defs[d].name = unique(renamed, &mut self.names);
            }
        }
        v.name = new;
    }

    pub(super) fn union_mode(
        &self,
        o: &serde_json::Map<String, Value>,
        branches: &[(Value, String)],
        out: &mut [Variant],
    ) -> UnionMode {
        let resolved: Vec<Option<serde_json::Map<String, Value>>> = branches
            .iter()
            .map(|(b, _)| self.deref(b).and_then(|(v, _)| v.as_object().cloned()).map(|m| self.flatten_all_of(m)))
            .collect();
        let all_objects = resolved.iter().all(Option::is_some)
            && out.iter().all(|v| matches!(self.space_kind(&v.ty), JsonKind::Object | JsonKind::Any));
        // 1. Explicit discriminator.
        if let Some(d) = o.get("discriminator").and_then(Value::as_object)
            && let Some(prop) = d.get("propertyName").and_then(Value::as_str)
            && all_objects
        {
            let mapping: Vec<(String, String)> = d
                .get("mapping")
                .and_then(Value::as_object)
                .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect())
                .unwrap_or_default();
            for (i, (b, _)) in branches.iter().enumerate() {
                let r = branch_ref(b);
                let target = r.and_then(|r| self.doc.local_pointer(r));
                let mut tags: Vec<String> = mapping
                    .iter()
                    .filter(|(_, m)| {
                        let mt = self
                            .doc
                            .local_pointer(m)
                            .or_else(|| Some(format!("/components/schemas/{}", escape_token(m))));
                        mt.is_some() && mt == target
                    })
                    .map(|(k, _)| k.clone())
                    .collect();
                if tags.is_empty() {
                    if let Some(c) = resolved[i].as_ref().and_then(|m| const_of(m, prop)) {
                        tags.push(c);
                    } else if let Some(r) = r {
                        // Implicit mapping: the component name.
                        tags.push(self.ref_name(r));
                    }
                }
                out[i].tags = tags;
            }
            let default = d.get("defaultMapping").and_then(Value::as_str).and_then(|dm| {
                let t = self.doc.local_pointer(dm);
                branches.iter().position(|(b, _)| branch_ref(b).and_then(|r| self.doc.local_pointer(r)) == t)
            });
            // A tag value of two branches picks neither, and a branch without a tag that is not the default is never
            // picked: the union is then decoded as if it had no discriminator.
            let all: Vec<&String> = out.iter().flat_map(|v| &v.tags).collect();
            let reachable = out.iter().enumerate().all(|(i, v)| !v.tags.is_empty() || default == Some(i));
            if reachable && all.iter().collect::<BTreeSet<_>>().len() == all.len() {
                return UnionMode::Tagged { property: prop.to_owned(), default };
            }
            for v in out.iter_mut() {
                v.tags.clear();
            }
        }
        // 2. Inferred tag: one property with a distinct constant in every branch.
        if all_objects && let Some(mode) = inferred_tag(branches, &resolved, out) {
            return mode;
        }
        // 3. Distinct JSON kinds.
        let kinds: Vec<JsonKind> = out.iter().map(|v| self.space_kind(&v.ty)).collect();
        if kinds_apart(&kinds) {
            return UnionMode::ByKind;
        }
        UnionMode::Untagged
    }

    pub(super) fn flatten_all_of(&self, mut m: serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
        let Some(Value::Array(members)) = m.get("allOf").cloned() else { return m };
        let mut props = json::object(&m, "properties").cloned().unwrap_or_default();
        for mem in members {
            if let Some((mv, _)) = self.deref(&mem)
                && let Some(p) = json::object(&mv, "properties")
            {
                for (k, v) in p {
                    props.entry(k.clone()).or_insert(v.clone());
                }
            }
        }
        m.insert("properties".into(), Value::Object(props));
        m
    }

    pub(super) fn space_kind(&self, ty: &Ty) -> JsonKind {
        Kinds::remembering(&self.defs, &self.kinds).of(ty)
    }

    /// Returns `type: [string, integer]` to union by JSON kind.
    pub(super) fn multi_type(
        &mut self,
        o: &serde_json::Map<String, Value>,
        types: &[&str],
        ptr: &str,
        name: &Name,
    ) -> Kind {
        let mut variants = vec![];
        for t in types {
            let mut single = o.clone();
            single.insert("type".into(), Value::String(t.to_string()));
            let ty = self.ty(&Value::Object(single), &format!("{ptr}/type/{t}"), &name.and(&Name::new(t)));
            // The keywords sit on the schema with the `type` list. Whatever contains that schema checks them.
            variants.push(Variant { name: Name::new(t), ty, tags: vec![], constraints: Constraints::default() });
        }
        // integer + number overlap: integer must be tried first (ByKind handles it).
        let kinds: BTreeSet<JsonKind> = variants.iter().map(|v| self.space_kind(&v.ty)).collect();
        let mode = if kinds.len() == variants.len() { UnionMode::ByKind } else { UnionMode::Untagged };
        Kind::Union(Union { variants, mode, open: false, rest: false, exclusive: false })
    }
}

/// Returns the `additionalProperties` that the struct of a merged `allOf` stores for `ap` of `schema`. Beside the
/// `patternProperties` of its schema it judges only the names that no pattern matches, and the merged struct keeps no
/// patterns: it stores any value (`true`), which the check of that schema judges by its name.
fn stored_additional(schema: &serde_json::Map<String, Value>, ap: &Value) -> Value {
    if schema.contains_key("patternProperties") && ap.is_object() { Value::Bool(true) } else { ap.clone() }
}

/// Can a union whose variants have `kinds` pick its variant by the JSON kind of a value? Not when a kind is `Any` or
/// two are equal, nor with an integer and a number: an integer is a number too, and the number branch may accept one
/// that the integer branch refuses.
fn kinds_apart(kinds: &[JsonKind]) -> bool {
    let distinct: BTreeSet<&JsonKind> = kinds.iter().collect();
    !kinds.contains(&JsonKind::Any)
        && distinct.len() == kinds.len()
        && !(distinct.contains(&JsonKind::Integer) && distinct.contains(&JsonKind::Number))
}

/// Picks the mode of a union while it is built. A variant whose type is still being built then has no kind yet, so the
/// union tries its variants in order. Once every type is built, such a union whose variants have distinct kinds picks
/// by kind, as one built later would. Repeated until nothing changes: a union's kind can depend on another union.
pub(super) fn by_kind_when_known(defs: &mut [TypeDef]) {
    loop {
        let mut known = Kinds::new(defs);
        let settle: Vec<usize> = (0..defs.len())
            .filter(|&i| {
                let Kind::Union(u) = &defs[i].kind else { return false };
                if u.mode != UnionMode::Untagged {
                    return false;
                }
                kinds_apart(&u.variants.iter().map(|v| known.of(&v.ty)).collect::<Vec<_>>())
            })
            .collect();
        if settle.is_empty() {
            return;
        }
        for i in settle {
            if let Kind::Union(u) = &mut defs[i].kind {
                u.mode = UnionMode::ByKind;
            }
        }
    }
}

/// Most string values an inline branch's variant is named after (`OptimizingOrDone`). More look like a list.
pub(super) const MAX_HINT_VALUES: usize = 3;

/// Returns the `$ref` of a union branch, also when distributing an `allOf` wrapped it (`{allOf: [{$ref: X}, rest]}`).
pub(super) fn branch_ref(b: &Value) -> Option<&str> {
    b.get("$ref").and_then(Value::as_str).or_else(|| {
        let first = b.get("allOf")?.as_array()?.first()?;
        first.get("$ref").and_then(Value::as_str)
    })
}

/// Returns the object keywords of a schema that apply beside its `allOf` or union: `type`, `properties`, `required` and
/// `additionalProperties`. `None` when it has no properties or requirements of its own.
/// Returns whether `key` is an object keyword that applies to every branch of a union beside it.
fn distributed_keyword(key: &str) -> bool {
    matches!(key, "type" | "properties" | "required" | "additionalProperties")
}

pub(super) fn own_object_keywords(o: Option<&serde_json::Map<String, Value>>) -> Option<Value> {
    let o = o?;
    let has = |k: &str| match o.get(k) {
        Some(Value::Object(m)) => !m.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        _ => false,
    };
    if !has("properties") && !has("required") {
        return None;
    }
    let own: serde_json::Map<String, Value> =
        o.iter().filter(|(k, _)| distributed_keyword(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    Some(Value::Object(own))
}

/// Returns a name an inline branch suggests for its variant: its string values as tags are named (`enum: [ok]` is `Ok`,
/// `enum: [optimizing, done]` is `OptimizingOrDone`, up to three) or its one property (`{error: ...}` is `Error`).
pub(super) fn branch_hint(b: &Value) -> Option<String> {
    if let Some(Value::Array(values)) = b.get("enum") {
        let strings: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
        return (strings.len() == values.len() && (1..=MAX_HINT_VALUES).contains(&strings.len()))
            .then(|| strings.join(" or "));
    }
    if let Some(Value::String(v)) = b.get("const") {
        return Some(v.clone());
    }
    match b.get("properties") {
        Some(Value::Object(props)) if props.len() == 1 => props.keys().next().cloned(),
        _ => None,
    }
}

/// Returns the branches of a `oneOf` or `anyOf` other than `null`, as `union` types them. One left makes the union an
/// alias of that branch.
pub(super) fn only_non_null_branch(s: &Value) -> Vec<&Value> {
    let key = if s.get("oneOf").is_some() { "oneOf" } else { "anyOf" };
    json::array(s, key).filter(|b| !is_null_branch(b)).collect()
}

/// Returns a `oneOf` or `anyOf` branch that only `null` passes. It is the `Other` of the union and no variant of its
/// own.
pub(super) fn is_null_branch(b: &Value) -> bool {
    b.get("type").and_then(Value::as_str) == Some("null") || b.get("const") == Some(&Value::Null)
}

pub(crate) fn kind_name(ty: &Ty) -> &'static str {
    match ty {
        Ty::Leaf(Leaf::Bool) => "Bool",
        Ty::Leaf(Leaf::Int(_)) => "Integer",
        Ty::Leaf(Leaf::F32 | Leaf::F64 | Leaf::Decimal | Leaf::Decimal128) => "Number",
        Ty::Leaf(Leaf::String) => "String",
        Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) => "Array",
        Ty::Map(_) => "Object",
        Ty::Leaf(Leaf::Unit) => "Null",
        Ty::Leaf(_) | Ty::Named(_) | Ty::Option(_) | Ty::Indirect(_) => "Value",
    }
}

pub(crate) fn strip_common_prefix(vs: &mut [Variant]) {
    if vs.len() < 2 {
        return;
    }
    let names: Vec<&Name> = vs.iter().map(|v| &v.name).collect();
    let Some(cut) = Name::without_common_prefix(&names) else { return };
    let unique_names: BTreeSet<String> = cut.iter().map(Name::key).collect();
    if unique_names.len() == cut.len() && cut.iter().all(|c| !c.is("other")) {
        for (v, c) in vs.iter_mut().zip(cut) {
            v.name = c;
        }
    }
}

/// Returns a union tagged by one property with distinct constants in every branch
/// (a conditional union's fallback branch accepts every other value).
pub(crate) fn inferred_tag(
    branches: &[(Value, String)],
    resolved: &[Option<serde_json::Map<String, Value>>],
    out: &mut [Variant],
) -> Option<UnionMode> {
    let candidates: Vec<String> = resolved
        .first()?
        .as_ref()?
        .get("properties")
        .and_then(Value::as_object)
        .map(|p| p.keys().cloned().collect())?;
    let fallback = branches.iter().position(|(b, _)| b.get(FALLBACK) == Some(&Value::Bool(true)));
    for prop in candidates {
        let tags: Option<Vec<Vec<String>>> = resolved
            .iter()
            .enumerate()
            .map(|(i, r)| if Some(i) == fallback { Some(vec![]) } else { r.as_ref().and_then(|m| consts_of(m, &prop)) })
            .collect();
        let Some(tags) = tags else { continue };
        // A branch that does not require the property also accepts a value without it: no tag then picks it.
        let required = resolved
            .iter()
            .enumerate()
            .all(|(i, r)| Some(i) == fallback || r.as_ref().is_some_and(|m| requires(m, &prop)));
        if !required {
            continue;
        }
        let all: Vec<&String> = tags.iter().flatten().collect();
        let set: BTreeSet<&String> = all.iter().copied().collect();
        if set.len() == all.len() && !all.is_empty() {
            for (v, tag) in out.iter_mut().zip(tags) {
                v.tags = tag;
            }
            return Some(UnionMode::Tagged { property: prop, default: fallback });
        }
    }
    None
}

/// Does a branch require `prop`, in its own `required` or in that of one of its `allOf` members?
fn requires(m: &serde_json::Map<String, Value>, prop: &str) -> bool {
    let own = |m: &serde_json::Map<String, Value>| {
        m.get("required").and_then(Value::as_array).is_some_and(|r| r.iter().any(|x| x == prop))
    };
    own(m)
        || m.get("allOf").and_then(Value::as_array).is_some_and(|all| all.iter().filter_map(Value::as_object).any(own))
}

/// Returns the string values that a branch pins `prop` to. That is its `const` or every value of its `enum`.
pub(crate) fn consts_of(m: &serde_json::Map<String, Value>, prop: &str) -> Option<Vec<String>> {
    if let Some(c) = const_of(m, prop) {
        return Some(vec![c]);
    }
    let values = m.get("properties")?.get(prop)?.get("enum")?.as_array()?;
    let strings: Option<Vec<String>> = values.iter().map(json::owned_str).collect();
    strings.filter(|s| !s.is_empty())
}

pub(crate) fn const_of(m: &serde_json::Map<String, Value>, prop: &str) -> Option<String> {
    let p = m.get("properties")?.get(prop)?;
    if let Some(c) = p.get("const").and_then(Value::as_str) {
        return Some(c.to_owned());
    }
    match p.get("enum").and_then(Value::as_array) {
        Some(values) if values.len() == 1 => values[0].as_str().map(String::from),
        _ => None,
    }
}

pub(crate) fn const_ty(c: &Value) -> Ty {
    match c {
        Value::Bool(_) => Ty::Leaf(Leaf::Bool),
        Value::Number(n) if n.is_i64() || n.is_u64() => Ty::Leaf(Leaf::Int(Int::I64)),
        Value::Number(_) => Ty::Leaf(Leaf::F64),
        Value::String(_) => Ty::Leaf(Leaf::String),
        Value::Null => Ty::Leaf(Leaf::Unit),
        Value::Array(_) | Value::Object(_) => Ty::Leaf(Leaf::Any),
    }
}

pub(crate) fn str_enum(values: &[&str]) -> Kind {
    let mut taken = reserved(&["Other"]);
    let mut seen_wire = BTreeSet::new();
    let wires: Vec<&str> = values.iter().copied().filter(|w| seen_wire.insert(*w)).collect();
    // A leading sign is a word, as in `Minus1`: `-name` is `MinusName`, not a second `Name`.
    let name = |w: &str| {
        let word = |rest: &str| rest.starts_with(|c: char| c.is_ascii_alphabetic());
        match w.split_at_checked(1) {
            Some(("-", rest)) if word(rest) => Name::new(&format!("minus-{rest}")),
            Some(("+", rest)) if word(rest) => Name::new(&format!("plus-{rest}")),
            _ => Name::new(w),
        }
    };
    let names = unique_sorted(wires.iter().map(|w| (name(w), (w.len(), *w))).collect(), &mut taken);
    let vs = names.into_iter().zip(wires).map(|(name, w)| EnumValue { name, wire: w.to_owned(), doc: None }).collect();
    Kind::StrEnum(vs)
}

/// Returns a schema that the description declares: a component schema, or the schema of a component parameter or
/// header.
pub(super) fn named_by_description(ptr: &str) -> bool {
    let entry = |section: &str, tail: &str| {
        ptr.strip_prefix(section).and_then(|rest| rest.strip_suffix(tail)).is_some_and(|key| !key.contains('/'))
    };
    entry("/components/schemas/", "")
        || entry("/components/parameters/", "/schema")
        || entry("/components/headers/", "/schema")
}

pub(crate) fn is_annotation_only(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.keys().all(|k| annotation(k)))
}

pub(crate) fn has_ref_only(o: &serde_json::Map<String, Value>) -> bool {
    o.contains_key("$ref") && o.keys().all(|k| k == "$ref" || annotation(k))
}

/// The value of a `type` keyword for these names. That is one string or a list.
pub(super) fn types_value(types: &[String]) -> Value {
    match types {
        [one] => Value::String(one.clone()),
        many => Value::Array(many.iter().cloned().map(Value::String).collect()),
    }
}

/// Returns an object that admits no property at all: `additionalProperties: false` with nothing declared and no
/// `patternProperties` or `unevaluatedProperties` to admit a name. Only `{}` is valid. It is an empty closed struct
/// and not a map of anything.
pub(super) fn only_empty(o: &serde_json::Map<String, Value>) -> bool {
    o.get("additionalProperties") == Some(&Value::Bool(false))
        && json::object(o, "properties").is_none_or(serde_json::Map::is_empty)
        && !o.contains_key("patternProperties")
        && !o.contains_key("unevaluatedProperties")
}

/// Returns the title and description of a schema joined.
pub(crate) fn doc_of(s: &Value) -> Option<String> {
    with_external_docs(text_of(s), s)
}

/// Returns `title` and `description`.
pub(crate) fn text_of(s: &Value) -> Option<String> {
    let title = s.get("title").and_then(Value::as_str);
    let desc = s.get("description").and_then(Value::as_str);
    match (title, desc) {
        (Some(t), Some(d)) => Some(format!("{t}\n\n{d}")),
        (Some(t), None) => Some(t.to_owned()),
        (None, Some(d)) => Some(d.to_owned()),
        (None, None) => None,
    }
}

/// Returns `doc` followed by the `externalDocs` link of the object if there is one.
pub(crate) fn with_external_docs(doc: Option<String>, s: &Value) -> Option<String> {
    let Some(url) = s.pointer("/externalDocs/url").and_then(Value::as_str).map(str::trim).filter(|u| !u.is_empty())
    else {
        return doc;
    };
    let line =
        match s.pointer("/externalDocs/description").and_then(Value::as_str).map(str::trim).filter(|d| !d.is_empty()) {
            Some(d) => format!("See also: {d} ({url})"),
            None => format!("See also: {url}"),
        };
    Some(match doc {
        Some(d) => format!("{d}\n\n{line}"),
        None => line,
    })
}

pub(crate) fn kind_in(defs: &[TypeDef], ty: &Ty) -> JsonKind {
    Kinds::new(defs).of(ty)
}

/// The JSON kinds of the named types of `defs`, each found once. A union of unions asks for the kind of each type
/// again on every path to it: found afresh each time, that grows with the paths and not with the types. `known` keeps
/// the kinds that are final across calls: a builder asks once per union, and a chain of unions would walk every union
/// before it each time.
pub(crate) struct Kinds<'d> {
    defs: &'d [TypeDef],
    /// The types met so far.
    found: Seen,
    known: Option<&'d RefCell<Vec<Option<JsonKind>>>>,
    /// Whether the kind being found met a type still being built or a cycle: then it is not final.
    unsettled: bool,
}

/// Where finding the kind of a named type is.
#[derive(Clone, Copy)]
pub(super) enum Found {
    /// Met again while it is found, the type is on a cycle and accepts any value.
    Finding,
    Kind(JsonKind),
}

/// The types that a [`Kinds`] met. One call stores only those it reaches, so it costs what it reaches and not the whole
/// description. A pass over every type indexes them all, so each lookup costs the same whatever the size.
enum Seen {
    Reached(BTreeMap<usize, Found>),
    Every(Vec<Option<Found>>),
}

impl Seen {
    fn get(&self, i: usize) -> Option<Found> {
        match self {
            Self::Reached(map) => map.get(&i).copied(),
            Self::Every(all) => all[i],
        }
    }

    fn insert(&mut self, i: usize, found: Found) {
        match self {
            Self::Reached(map) => _ = map.insert(i, found),
            Self::Every(all) => all[i] = Some(found),
        }
    }
}

impl<'d> Kinds<'d> {
    pub(crate) fn new(defs: &'d [TypeDef]) -> Self {
        Self { defs, found: Seen::Reached(BTreeMap::new()), known: None, unsettled: false }
    }

    /// [`Kinds::new`] for asking the kind of every type of `defs`.
    pub(crate) fn every(defs: &'d [TypeDef]) -> Self {
        Self { found: Seen::Every(vec![None; defs.len()]), ..Self::new(defs) }
    }

    /// [`Kinds::new`] that loads and keeps the final kinds in `known`.
    fn remembering(defs: &'d [TypeDef], known: &'d RefCell<Vec<Option<JsonKind>>>) -> Self {
        Self { known: Some(known), ..Self::new(defs) }
    }

    pub(crate) fn of(&mut self, ty: &Ty) -> JsonKind {
        match ty {
            Ty::Leaf(Leaf::Bool) => JsonKind::Bool,
            Ty::Leaf(Leaf::Int(_)) => JsonKind::Integer,
            Ty::Leaf(Leaf::F32 | Leaf::F64 | Leaf::Decimal | Leaf::Decimal128) => JsonKind::Number,
            Ty::Leaf(Leaf::String | Leaf::Bytes | Leaf::Binary | Leaf::Format(_)) => JsonKind::String,
            Ty::Leaf(Leaf::Any) => JsonKind::Any,
            Ty::Leaf(_) => JsonKind::Null,
            Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) => JsonKind::Array,
            Ty::Map(_) => JsonKind::Object,
            Ty::Option(t) | Ty::Indirect(t) => self.of(t),
            Ty::Named(id) => self.named(id.0),
        }
    }

    fn named(&mut self, i: usize) -> JsonKind {
        if let Some(kind) = self.known.and_then(|k| k.borrow().get(i).copied().flatten()) {
            return kind;
        }
        match self.found.get(i) {
            Some(Found::Kind(kind)) => return kind,
            Some(Found::Finding) => {
                self.unsettled = true;
                return JsonKind::Any;
            }
            None => {}
        }
        self.found.insert(i, Found::Finding);
        let outer = std::mem::replace(&mut self.unsettled, false);
        let defs = self.defs;
        let kind = match &defs[i].kind {
            Kind::Struct(_) => JsonKind::Object,
            Kind::StrEnum(_) => JsonKind::String,
            Kind::Checked(c) => self.of(&c.base),
            Kind::IntEnum(_) => JsonKind::Integer,
            Kind::Const(v) => value_kind(v),
            // A closed union whose variants share a kind has that kind. An open one accepts any value.
            Kind::Union(u) if !u.open => {
                let mut kinds = u.variants.iter().map(|v| self.of(&v.ty));
                let first = kinds.next().unwrap_or(JsonKind::Any);
                if kinds.all(|k| k == first) { first } else { JsonKind::Any }
            }
            Kind::Union(_) => JsonKind::Any,
            Kind::Pending => {
                self.unsettled = true;
                JsonKind::Any
            }
            Kind::Alias(t) | Kind::Newtype(t) => self.of(t),
        };
        self.found.insert(i, Found::Kind(kind));
        if !self.unsettled
            && let Some(known) = self.known
        {
            let mut known = known.borrow_mut();
            if known.len() <= i {
                known.resize(i + 1, None);
            }
            known[i] = Some(kind);
        }
        self.unsettled |= outer;
        kind
    }
}

impl Builder<'_> {
    /// Does the JSON pointer `tokens` (unescaped) reach a value of `ty`? A property must be declared, an index must be
    /// one of an array. A map, an untyped value, a union or a type still being built may hold anything.
    pub(crate) fn pointer_reaches(&self, ty: &Ty, tokens: &[String]) -> bool {
        let Some((first, rest)) = tokens.split_first() else { return true };
        match self.unaliased(ty) {
            Ty::Named(id) => match &self.defs[id.0].kind {
                Kind::Struct(s) => s.fields.iter().find(|f| f.wire == *first).map_or_else(
                    || s.additional.is_some() || !s.patterns.is_empty(),
                    |f| self.pointer_reaches(&f.ty, rest),
                ),
                Kind::Alias(t) => self.pointer_reaches(t, tokens),
                Kind::Union(_) | Kind::Pending | Kind::Newtype(_) => true,
                Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Checked(_) => false,
            },
            Ty::Vec(t) | Ty::Array(t, _) => first.parse::<usize>().is_ok() && self.pointer_reaches(t, rest),
            Ty::Option(t) | Ty::Indirect(t) => self.pointer_reaches(t, tokens),
            Ty::Map(_) | Ty::Leaf(Leaf::Any) => true,
            Ty::Tuple(items) => {
                first.parse::<usize>().ok().and_then(|i| items.get(i)).is_some_and(|t| self.pointer_reaches(t, rest))
            }
            Ty::Leaf(_) => false,
        }
    }

    /// Warns once for the object of `fields` when some of its unwrapped XML arrays share an item name: their items are
    /// written side by side, and none reads back its own.
    fn warn_xml_item_collisions(&mut self, fields: &[Field], ptr: &str) {
        let mut items: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        let lists = fields.iter().filter(|f| matches!(self.unaliased(f.ty.non_null()), Ty::Vec(_)));
        for f in lists.filter(|f| !f.xml.wrapped && !f.xml.attribute) {
            let item = f.xml.item.clone().or_else(|| f.xml.name.clone()).unwrap_or_else(|| f.wire.clone());
            items.entry(item).or_default().push(&f.wire);
        }
        let shared: Vec<String> = items
            .iter()
            .filter(|(_, wires)| wires.len() > 1)
            .map(|(item, wires)| {
                format!("{} as `<{item}>`", wires.iter().map(|w| format!("`{w}`")).collect::<Vec<_>>().join(", "))
            })
            .collect();
        if !shared.is_empty() {
            self.diags.warning(
                ptr,
                format!(
                    "unwrapped XML arrays share an item name ({}), so their items mix and none reads back its own. \
                     Set `xml.wrapped` on all but one or rename their items",
                    shared.join("; ")
                ),
            );
        }
    }
}

/// The rank of each branch, from 1, by `texts`, the sorted text of its schema: an untitled inline branch is numbered by
/// it, so a reorder of the branches renames none of them.
fn text_ranks(texts: &[String]) -> BTreeMap<usize, usize> {
    let mut by_text: Vec<usize> = (0..texts.len()).collect();
    by_text.sort_by_key(|i| texts.get(*i));
    by_text.into_iter().zip(1..).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::diag::Diagnostics;
    use crate::ir::names::Reserved;
    use crate::ir::types::TypeId;
    use crate::ir::types::build::keywords::MAX_ALIAS_HOPS;
    use crate::json::Doc;

    /// Returns the types of the components `schemas`.
    fn build(schemas: &Value) -> Vec<TypeDef> {
        let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}));
        let mut d = Diagnostics::default();
        let mut b = Builder::new(&doc, &mut d, Reserved::default());
        b.components();
        b.finish().defs
    }

    /// Returns the index of the type `name` among `defs`.
    fn id(defs: &[TypeDef], name: &str) -> usize {
        defs.iter().position(|d| d.name == Name::new(name)).unwrap_or_else(|| panic!("no {name}"))
    }

    /// Runs `check` on a builder of a document with the components `schemas`, before it builds them.
    fn with_builder(schemas: &Value, check: impl FnOnce(&mut Builder<'_>)) {
        let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}));
        let mut d = Diagnostics::default();
        check(&mut Builder::new(&doc, &mut d, Reserved::default()));
    }

    /// Returns the union `name` of `defs`.
    fn union<'a>(defs: &'a [TypeDef], name: &str) -> &'a Union {
        let Kind::Union(u) = &defs[id(defs, name)].kind else { panic!("{name}: a union") };
        u
    }

    /// Returns the variant names of the union `name` of `defs`.
    fn variant_names(defs: &[TypeDef], name: &str) -> Vec<String> {
        union(defs, name).variants.iter().map(|v| v.name.key()).collect()
    }

    /// Beside `patternProperties` that no struct stores, `additionalProperties` judges only the names that no pattern
    /// matches: the struct stores any value.
    #[test]
    fn additional_properties_beside_unstored_patterns_store_any_value() {
        let defs = build(&json!({"Order": {"type": "object", "properties": {"sku": {}},
            "patternProperties": {"(": {"type": "integer"}}, "additionalProperties": {"type": "string"}}}));
        let Kind::Struct(st) = &defs[id(&defs, "Order")].kind else { panic!("a struct") };
        assert_eq!(st.additional, Some(Ty::Leaf(Leaf::Any)));
    }

    /// A union reaches itself through a branch, or through a chain of unions no longer than the alias hops.
    #[test]
    fn a_union_reaches_itself_through_its_branches() {
        let chain = |n: usize| {
            let schemas: serde_json::Map<String, Value> = (0..n)
                .map(|i| (format!("U{i}"), json!({"oneOf": [{"$ref": format!("#/components/schemas/U{}", (i + 1) % n)}, {"type": "string"}]})))
                .collect();
            Value::Object(schemas)
        };
        for (n, reaches) in [(1, true), (2, true), (MAX_ALIAS_HOPS, true), (MAX_ALIAS_HOPS + 1, false)] {
            with_builder(&chain(n), |b| {
                let u0 = b.doc.root["components"]["schemas"]["U0"].clone();
                assert_eq!(b.branches_reach(&u0, "/components/schemas/U0", 0), reaches, "a cycle of {n}");
                assert!(!b.branches_reach(&u0, "/components/schemas/Other", 0), "a cycle of {n} misses Other");
            });
        }
    }

    /// A nested pure `allOf` is lifted out up to the depth bound.
    #[test]
    fn nested_all_of_members_are_lifted_up_to_the_depth_bound() {
        with_builder(&json!({}), |b| {
            let inner = || json!({"allOf": [{"minLength": 1}]});
            let outer = json!({"allOf": [inner()]});
            assert_eq!(b.flat_members(&[inner()], MAX_SCHEMA_DEPTH - 1), [json!({"minLength": 1})]);
            assert_eq!(b.flat_members(&[inner()], MAX_SCHEMA_DEPTH), [inner()]);
            assert_eq!(b.flat_members(&[outer], MAX_SCHEMA_DEPTH - 1), [inner()]);
        });
    }

    /// The keywords beside a union are in every branch only when they are object keywords that it distributes.
    #[test]
    fn keywords_beside_a_union_are_in_every_branch_only_when_distributed() {
        with_builder(&json!({}), |b| {
            let union = json!({"oneOf": [{"type": "object"}, {"type": "object"}], "properties": {"sku": {}}});
            assert!(b.in_every_branch(&union, &json!({"properties": {"sku": {}}}), "/x"));
            assert!(!b.in_every_branch(&union, &json!({"minProperties": 1}), "/x"));
            assert!(!b.in_every_branch(&json!({"properties": {"sku": {}}}), &json!({"properties": {"sku": {}}}), "/x"));
        });
    }

    /// A pointer through the `allOf: [{$ref}, rest]` of a `$ref` with siblings is the pointer of the object that holds
    /// the `$ref`.
    #[test]
    fn a_pointer_through_a_ref_with_siblings_is_written_without_its_all_of() {
        let schemas = json!({"Order": {"$ref": "#/components/schemas/Base", "oneOf": [{}, {}]}, "Base": {"allOf": [{}, {}], "oneOf": [{}, {}]}});
        with_builder(&schemas, |b| {
            assert_eq!(b.written("/components/schemas/Order/allOf/1/oneOf"), "/components/schemas/Order/oneOf");
            assert_eq!(b.written("/components/schemas/Base/allOf/1"), "/components/schemas/Base/allOf/1");
            assert_eq!(b.written("/components/schemas/Base/oneOf/1"), "/components/schemas/Base/oneOf/1");
        });
    }

    /// Members with the same text keep their order.
    #[test]
    fn twin_members_rank_in_their_order() {
        with_builder(&json!({"Order": {"allOf": [{"minLength": 1}, {"minLength": 1}, {"maxLength": 1}]}}), |b| {
            let at = "/components/schemas/Order/allOf";
            let ranks: Vec<_> = (0..3).map(|i| b.member_rank(at, i)).collect();
            assert_eq!(ranks, [Some(1), Some(2), Some(0)]);
        });
    }

    /// The merged struct of an `allOf` stores the names that `patternProperties` of a member judges, and the
    /// `additionalProperties` of a member without patterns.
    #[test]
    fn a_merged_all_of_stores_what_its_members_judge() {
        let defs = build(&json!({
            "Judged": {"allOf": [{"type": "object", "properties": {"a": {}}, "patternProperties": {"^x-": {}}}, {"properties": {"b": {}}}]},
            "Extra": {"allOf": [{"type": "object", "properties": {"a": {}}, "additionalProperties": {"type": "string"}}, {"properties": {"b": {}}}]}
        }));
        let additional = |name: &str| {
            let Kind::Struct(st) = &defs[id(&defs, name)].kind else { panic!("{name}: a struct") };
            st.additional.clone()
        };
        assert_eq!(additional("Judged"), Some(Ty::Leaf(Leaf::Any)));
        assert_eq!(additional("Extra"), Some(Ty::Leaf(Leaf::String)));
    }

    /// An `allOf` of non-objects is the first member, narrowed to the types that every member allows.
    #[test]
    fn an_all_of_of_scalars_narrows_its_types() {
        let defs = build(&json!({
            "Wide": {"type": ["string", "integer"]},
            "Same": {"allOf": [{"$ref": "#/components/schemas/Wide"}, {"type": ["string", "integer"]}]},
            "Null": {"allOf": [{"type": ["string", "null"]}, {"type": "string", "enum": ["a", null]}]}
        }));
        let alias = |name: &str| {
            let Kind::Alias(t) = &defs[id(&defs, name)].kind else { panic!("{name}: an alias") };
            t.clone()
        };
        assert_eq!(alias("Same"), Ty::Named(TypeId(id(&defs, "Wide"))));
        assert_eq!(alias("Null"), Ty::Option(Box::new(Ty::Leaf(Leaf::String))));
    }

    /// Untitled inline branches are numbered by the sorted text of their schemas: the first keeps the bare name.
    #[test]
    fn untitled_branches_are_numbered_by_their_text() {
        let defs = build(
            &json!({"Order": {"oneOf": [{"type": "object", "minProperties": 2}, {"type": "object", "maxProperties": 1}]}}),
        );
        assert_eq!(variant_names(&defs, "Order"), ["Object2", "Object"]);
    }

    /// Branches that each take any value stay: none is next to a typed branch.
    #[test]
    fn branches_that_take_any_value_alone_stay() {
        let defs = build(&json!({"Note": {"oneOf": [{"$comment": "one"}, {"description": "two"}]}}));
        assert_eq!(union(&defs, "Note").variants.len(), 2);
    }

    /// A `type` list of distinct kinds picks by kind, an integer before a number.
    #[test]
    fn a_type_list_picks_its_variant_by_kind() {
        let defs = build(&json!({"Amount": {"type": ["integer", "number"]}}));
        assert_eq!(union(&defs, "Amount").mode, UnionMode::ByKind);
    }

    /// A union whose branch is a type still being built picks by kind once every type is built.
    #[test]
    fn a_union_of_a_type_built_later_picks_by_kind() {
        let defs = build(&json!({"Late": {"oneOf": [{"$ref": "#/components/schemas/Later"}, {"type": "string"}]},
            "Later": {"type": "object", "properties": {"late": {"$ref": "#/components/schemas/Late"}}}}));
        assert_eq!(union(&defs, "Late").mode, UnionMode::ByKind);
    }

    /// The branches beside `null` are the branches that are not only `null`.
    #[test]
    fn the_branches_beside_null_leave_out_null() {
        let s = json!({"anyOf": [{"type": "integer", "maximum": 10}, {"type": "null"}]});
        assert_eq!(only_non_null_branch(&s), [&json!({"type": "integer", "maximum": 10})]);
    }

    /// Variant names lose the prefix that they all share.
    #[test]
    fn variants_lose_their_common_prefix() {
        let event = |e: &str| json!({"type": "object", "properties": {e: {}}, "required": [e]});
        let defs = build(&json!({
            "OrderCreated": event("created"), "OrderPaid": event("paid"), "OrderShipped": event("shipped"),
            "OrderEvent": {"oneOf": [{"$ref": "#/components/schemas/OrderCreated"}, {"$ref": "#/components/schemas/OrderPaid"},
                {"$ref": "#/components/schemas/OrderShipped"}]}
        }));
        assert_eq!(variant_names(&defs, "OrderEvent"), ["Created", "Paid", "Shipped"]);
    }

    /// A `const` number is an integer when it is whole, negative too.
    #[test]
    fn a_const_number_is_an_integer_when_whole() {
        assert_eq!(const_ty(&json!(-1)), Ty::Leaf(Leaf::Int(Int::I64)));
        assert_eq!(const_ty(&json!(u64::MAX)), Ty::Leaf(Leaf::Int(Int::I64)));
        assert_eq!(const_ty(&json!(1.5)), Ty::Leaf(Leaf::F64));
    }

    /// An open union takes any value, whatever its variants share.
    #[test]
    fn an_open_union_is_of_any_kind() {
        let defs = build(&json!({"Code": {"oneOf": [{"type": "string"}, {"type": "string", "minLength": 2}, {}]}}));
        assert!(union(&defs, "Code").open);
        assert_eq!(Kinds::new(&defs).of(&Ty::Named(TypeId(id(&defs, "Code")))), JsonKind::Any);
    }

    /// A kind found while a type is still being built is not remembered: once built, the type has its own.
    #[test]
    fn a_kind_found_while_building_is_not_remembered() {
        let mut defs = build(
            &json!({"Line": {"$ref": "#/components/schemas/Product"}, "Product": {"type": "object", "properties": {"sku": {}}}}),
        );
        let (line, product) = (id(&defs, "Line"), id(&defs, "Product"));
        let known = RefCell::default();
        let built = std::mem::replace(&mut defs[product].kind, Kind::Pending);
        assert_eq!(Kinds::remembering(&defs, &known).of(&Ty::Named(TypeId(line))), JsonKind::Any);
        defs[product].kind = built;
        assert_eq!(Kinds::remembering(&defs, &known).of(&Ty::Named(TypeId(line))), JsonKind::Object);
    }

    /// The types of untitled inline branches are numbered by the sorted text of their schemas, not by their order.
    #[test]
    fn types_of_untitled_branches_are_numbered_in_text_order() {
        let defs = build(&json!({"Payment": {"oneOf": [
            {"type": "object", "properties": {"card": {"type": "string"}, "cvc": {"type": "string"}}},
            {"type": "object", "properties": {"iban": {"type": "string"}, "bic": {"type": "string"}}},
        ]}}));
        let mut names: Vec<String> =
            defs.iter().map(|d| d.name.pascal()).filter(|n| n.starts_with("Payment")).collect();
        names.sort();
        assert_eq!(names, ["Payment", "PaymentObject1", "PaymentObject2"]);
        let Kind::Struct(first) = &defs[id(&defs, "PaymentObject1")].kind else { panic!("a struct") };
        assert_eq!(first.fields[0].wire, "iban", "`bic` sorts before `card`");
    }
}
