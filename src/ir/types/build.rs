//! Reading schemas into the type graph: the `Builder` and the schema keywords it understands.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::cycles::break_cycles;
use super::rewrite::conditional_union;
use super::{
    Checked, Constraints, Format, Int, JsonKind, Kind, Leaf, Ty, TypeDef, TypeId, TypeSpace, UnionMode, XmlHint,
};
use crate::diag::Diagnostics;
use crate::ir::names::{Name, Reserved, unique, unique_sorted};
use crate::json;
use crate::json::Pointer;
use crate::json::join;
use crate::json::{Doc, Fields, Keyword, pointer};

mod constraints;
mod fits;
mod keywords;
mod kinds;
mod union;

use keywords::{
    MAX_TUPLE, MAX_TYPE_DEPTH, annotation, checked_scalar, fixed_len, inferred_kind, int_enum, int_enum_values,
    int_format, json_string_schema, struct_patterns, type_set, typed_const, values_union,
};
pub(crate) use keywords::{binary_media, literal_default, string_format};
use kinds::by_kind_when_known;
pub(crate) use kinds::{Kinds, kind_in};
use union::{const_ty, has_ref_only, is_null_branch, named_by_description, only_empty, str_enum};
pub(crate) use union::{doc_of, is_annotation_only, text_of, with_external_docs};

/// A schema that a typed check decodes the value as: the schema, its pointer when it has one, and the pointer that
/// names its type.
type Queued = (Value, Option<Pointer>, Pointer);

/// Builds a `TypeSpace` from schemas.
#[derive(Debug)]
pub(crate) struct Builder<'a> {
    /// The document being converted.
    pub doc: &'a Doc,
    /// Where problems are reported.
    pub diags: &'a mut Diagnostics,
    /// The dynamic anchors of the document: a `$dynamicRef` whose anchor several resources declare is not typed.
    dynamic: crate::schema_ids::Dynamic,
    /// Named types built so far.
    pub defs: Vec<TypeDef>,
    names: BTreeSet<String>,
    /// Names that operations start from. They are the names that the target keeps for itself as `unique` records them.
    pub(crate) reserved_operations: BTreeSet<String>,
    /// Pointer of a schema to its named type.
    by_ptr: BTreeMap<Pointer, TypeId>,
    /// Pointer of an unnamed schema a component points at (`#/x-ext/<hash>`) to that component's name.
    claimed: BTreeMap<Pointer, String>,
    /// Pointer of a non-component schema to its converted type (memo).
    ptr_cache: BTreeMap<Pointer, Ty>,
    in_progress: BTreeSet<Pointer>,
    /// A `$ref` with siblings being converted: its target and the siblings that constrain, to where it was met first.
    /// Met again inside its own conversion, it is the type being built there.
    ref_with_siblings: BTreeMap<(Pointer, String), Pointer>,
    /// Nesting depth of `ty` calls: a guard against runaway inline expansion.
    depth: usize,
    /// Objects without `additionalProperties` keep unknown keys too (config
    /// `keep_unknown_properties = true`); explicitly open objects always do.
    pub keep_unknown: bool,
    /// The generated crate's dependencies (`-` as `_`): an object-form `x-rust-type` refers to one of them.
    pub crates: Vec<String>,
    /// The description was Swagger 2.0: an optional property decodes `null` as absent
    /// ([`crate::ir::types::Presence::NullAsAbsent`]).
    pub from_v20: bool,
    /// The `$ref` targets whose keywords are being collected: one met again is a cycle, whose keywords its own type
    /// carries.
    reading: RefCell<Vec<Pointer>>,
    /// The schemas that typed checks decode the value as (`not`, `dependentSchemas`), by index, with the pointer of
    /// each when it has one and the pointer that names its type. `finish` builds a type for each.
    subschemas: RefCell<Vec<Queued>>,
    /// The index of each queued subschema by its pointer and its text: queuing one looks it up in one step.
    subschema_index: RefCell<BTreeMap<(Option<Pointer>, String), usize>>,
    /// Pointers whose subschemas are keyed by their text alone: equal ones below an `allOf` member or a nullable
    /// branch are one type, and their pointer only names it.
    unkeyed: RefCell<Vec<Pointer>>,
    /// The JSON kind of each type once it is final ([`Kinds`]).
    kinds: RefCell<Vec<Option<JsonKind>>>,
    /// Schemas that no generated check covers, by pointer, with what makes them so. `finish` reports each as an
    /// error.
    unchecked: RefCell<BTreeMap<Pointer, String>>,
    /// Schemas nested too deep to type where they are ([`MAX_TYPE_DEPTH`]): each a reserved type, filled from no
    /// depth by `finish`.
    deferred: Vec<(TypeId, Value, Pointer)>,
}

/// Returns `ty` with its aliases in `defs` followed. An alias chain can loop.
pub(super) fn unalias<'t>(defs: &'t [TypeDef], ty: &'t Ty) -> &'t Ty {
    ty.follow(|t| {
        if let Ty::Named(id) = t
            && let Kind::Alias(x) = &defs[id.0].kind
        {
            Some(x)
        } else {
            None
        }
    })
    .unwrap_or_else(|last| last)
}

impl<'a> Builder<'a> {
    /// Starts converting `doc`. No operation gets a name in `reserved`, the own names of the target.
    pub(crate) fn new(doc: &'a Doc, diags: &'a mut Diagnostics, reserved: Reserved<'_>) -> Self {
        Builder {
            doc,
            diags,
            dynamic: crate::schema_ids::dynamic(&doc.root),
            defs: vec![],
            names: BTreeSet::new(),
            reserved_operations: crate::ir::names::reserved(reserved.operations),
            by_ptr: BTreeMap::new(),
            claimed: BTreeMap::new(),
            ptr_cache: BTreeMap::new(),
            in_progress: BTreeSet::new(),
            ref_with_siblings: BTreeMap::new(),
            depth: 0,
            keep_unknown: false,
            crates: vec![],
            from_v20: false,
            reading: RefCell::new(vec![]),
            kinds: RefCell::default(),
            subschemas: RefCell::default(),
            subschema_index: RefCell::default(),
            unkeyed: RefCell::default(),
            unchecked: RefCell::default(),
            deferred: vec![],
        }
    }

    /// Registers and converts every `components.schemas` entry and keeps their names.
    pub(crate) fn components(&mut self) {
        let Some(Value::Object(schemas)) =
            pointer(&self.doc.root, &Pointer::from_escaped("/components/schemas")).cloned()
        else {
            return;
        };
        let mut ids = vec![];
        // Names that clash in Rust are numbered in the sorted order of the component names, so a reorder of the
        // description renames nothing: `Error` stays `Error` and `error` becomes `Error2`.
        let wire = |name: &String| (name.len(), name.clone());
        let group = schemas.keys().map(|name| (Name::new(name), wire(name))).collect();
        let named = unique_sorted(group, &mut self.names.clone());
        for ((name, schema), rust) in schemas.iter().zip(named) {
            let ptr = join(&Pointer::from_escaped("/components/schemas"), name);
            let base = Name::new(name);
            if rust.key() != base.key() {
                let kept =
                    schemas.keys().filter(|other| Name::new(other).key() == base.key()).min_by_key(|other| wire(other));
                let other = kept.map_or_else(String::new, |other| {
                    format!(" `{}`", join(&Pointer::from_escaped("/components/schemas"), other))
                });
                self.diags.warning(
                    &ptr,
                    format!(
                        "this component and{other} map to the same name in Rust: it is `{}` and the other keeps `{}`. \
                         Rename one of them",
                        rust.pascal(),
                        base.pascal()
                    ),
                );
            }
            let id = self.reserve(&rust, &ptr);
            // A component that only points at a schema without a name of its own (`#/x-ext/<hash>` of a bundler)
            // is that schema under the name of the component. References to either reach it. The first claims it.
            // A later one is an alias.
            let ptr = match self.unnamed_target(schema) {
                Some(target) if !self.by_ptr.contains_key(&target) => {
                    self.by_ptr.insert(target.clone(), id);
                    self.claimed.insert(target.clone(), name.clone());
                    target
                }
                Some(_) | None => ptr,
            };
            ids.push((id, ptr));
        }
        for (id, ptr) in ids {
            let schema = pointer(&self.doc.root, &ptr).cloned().unwrap_or(Value::Bool(true));
            self.fill(id, &schema, &ptr);
        }
    }

    /// Reports names for the values of an enum that are not one string for each value. A list names them by position, so a
    /// reordered `enum` renames them without a word: it warns. An object from value to name names each one.
    fn check_enum_names(&mut self, o: &serde_json::Map<String, Value>, values: &[i64], ptr: &Pointer) {
        for key in keywords::ENUM_NAMES {
            match o.get(*key) {
                Some(Value::Array(names)) if names.len() != values.len() || names.iter().any(|n| !n.is_string()) => {
                    self.diags.error(
                        join(ptr, key),
                        format!(
                            "`{key}` has {} entries for {} values: list one name for each value",
                            names.len(),
                            values.len()
                        ),
                    );
                }
                Some(Value::Array(_)) => self.diags.warning(
                    join(ptr, key),
                    format!(
                        "`{key}` names the values by position, so a reordered `enum` renames them. Write an object \
                         from value to name"
                    ),
                ),
                Some(Value::Object(names)) => {
                    let missing: Vec<String> = values
                        .iter()
                        .filter(|v| !names.get(&v.to_string()).is_some_and(Value::is_string))
                        .map(i64::to_string)
                        .collect();
                    if !missing.is_empty() {
                        self.diags.warning(
                            join(ptr, key),
                            format!(
                                "`{key}` names no value {}: the variants keep their default names. Name each value",
                                missing.join(", ")
                            ),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// Returns the name that a `$ref` gives. That is the name of the component, also through a pointer that a component
    /// claimed. Otherwise the last token of the pointer. An implicit discriminator mapping uses it on the wire.
    fn ref_name(&self, r: &str) -> String {
        let claimed = self.doc.local_pointer(r).and_then(|t| self.claimed.get(&t).cloned());
        claimed.unwrap_or_else(|| json::unescape_token(r.rsplit('/').next().unwrap_or(r)))
    }

    /// Returns where `schema` points when it is only a `$ref` to a local schema outside `components/schemas`.
    fn unnamed_target(&self, schema: &Value) -> Option<Pointer> {
        let o = schema.as_object().filter(|o| has_ref_only(o))?;
        let reference = o.keyword(Keyword::Ref)?.as_str()?;
        let target = self.doc.local_pointer(reference)?;
        (!target.starts_with(&Pointer::from_escaped("/components/schemas"))).then_some(target)
    }

    fn reserve(&mut self, name: &Name, ptr: &Pointer) -> TypeId {
        let name = unique(name.clone(), &mut self.names);
        let id = TypeId(self.defs.len());
        self.defs.push(TypeDef {
            name,
            pointer: Some(ptr.to_owned()),
            doc: None,
            kind: Kind::Pending,
            xml: XmlHint::default(),
            rust_type: None,
            examples: vec![],
            deprecated: false,
            component: named_by_description(ptr),
            own: Constraints::default(),
            lenient: false,
        });
        self.by_ptr.insert(ptr.to_owned(), id);
        id
    }

    /// Converts a component schema into the reserved def `id`.
    fn fill(&mut self, id: TypeId, schema: &Value, ptr: &Pointer) {
        let name = self.defs[id.0].name.clone();
        let doc = doc_of(schema);
        let kind = match self.named_kind(schema, ptr, &name) {
            Some(kind) => kind,
            None => Kind::Alias(self.ty(schema, ptr, &name)),
        };
        // An alias of itself (`A: {$ref: A}`) is meaningless: make it Any.
        let kind =
            if matches!(kind, Kind::Alias(Ty::Named(t)) if t == id) { Kind::Alias(Ty::Leaf(Leaf::Any)) } else { kind };
        self.defs[id.0].doc = doc;
        self.defs[id.0].kind = kind;
        self.defs[id.0].own = self.constraints_at_ptr(schema, ptr);
        // JSON Schema `examples` (an array) and the older `example`.
        let mut examples: Vec<(Pointer, Value)> = schema
            .keyword(Keyword::Example)
            .map(|v| (join(ptr, Keyword::Example.as_str()), v.clone()))
            .into_iter()
            .collect();
        if let Some(Value::Array(xs)) = schema.keyword(Keyword::Examples) {
            examples.extend(
                xs.iter()
                    .enumerate()
                    .map(|(i, v)| (join(&join(ptr, Keyword::Examples.as_str()), &i.to_string()), v.clone())),
            );
        }
        self.defs[id.0].examples = examples;
        self.defs[id.0].deprecated = schema.keyword(Keyword::Deprecated) == Some(&Value::Bool(true));
        // `x-rust-type: crate::domain::Money` reuses your type. So does the object form `{crate, version, path}`
        // when the crate is a dependency: `generate` checks that.
        let (path, krate) = match schema.get("x-rust-type") {
            Some(Value::String(p)) => (Some(p.as_str()), None),
            Some(Value::Object(o)) => (o.get("path").and_then(Value::as_str), o.get("crate").and_then(Value::as_str)),
            _ => (None, None),
        };
        let valid = path.filter(|p| p.trim_start_matches("::").split("::").all(crate::text::is_identifier));
        if let Some(p) = path.filter(|_| valid.is_none()) {
            self.diags.warning(
                join(ptr, "x-rust-type"),
                format!(
                    "`{p}` is not a path such as `crate::domain::Money`: generating a type instead. Name a type with \
                     generics with `pub type` in your crate"
                ),
            );
        }
        self.defs[id.0].rust_type = valid.map(String::from);
        if let Some(c) = krate.filter(|_| self.defs[id.0].rust_type.is_some())
            && !self.crates.contains(&c.replace('-', "_"))
        {
            let path = self.defs[id.0].rust_type.take().unwrap_or_default();
            self.diags.warning(
                join(ptr, "x-rust-type"),
                format!(
                    "`{path}` comes from crate `{c}`, which is not a dependency: generating a type instead. Add `{c}` \
                     to `[dependencies]`"
                ),
            );
        }
        self.defs[id.0].xml = XmlHint::of(schema);
    }

    /// Returns a property's `xml` object. Items' `$ref`s give the item name.
    fn xml_hint(&self, prop: &Value) -> XmlHint {
        // A property element is named by the property (or its own `xml.name`),
        // not by the referenced schema; items get the item schema's name.
        let mut hint = XmlHint::of(prop);
        if hint.item.is_none() {
            hint.item = self.array_items(prop).and_then(|items| self.xml_name(&items));
        }
        hint
    }

    /// Returns the `xml` object of a body's schema through `$ref`s. Its name and the name of its items go through `allOf`
    /// members too.
    pub(crate) fn root_xml(&self, s: &Value) -> XmlHint {
        let target = self.deref(s).map_or_else(|| s.clone(), |(target, _)| target);
        XmlHint { name: self.xml_name(s), ..self.xml_hint(&target) }
    }

    /// Returns the `items` schema of an array reached through `$ref` and `allOf`.
    fn array_items(&self, s: &Value) -> Option<Value> {
        self.doc.find_in_all_of(s, |s| s.keyword(Keyword::Items).cloned())
    }

    /// Returns `xml.name` of a schema through `$ref` and `allOf` members.
    fn xml_name(&self, s: &Value) -> Option<String> {
        self.doc.find_in_all_of(s, |s| XmlHint::of(s).name)
    }

    /// Is `ty` (through aliases) a struct?
    /// Returns `ty` past its aliases.
    pub(crate) fn unaliased<'t>(&'t self, ty: &'t Ty) -> &'t Ty {
        unalias(&self.defs, ty)
    }

    pub(crate) fn is_struct(&self, ty: &Ty) -> bool {
        matches!(unalias(&self.defs, ty), Ty::Named(id) if matches!(self.defs[id.0].kind, Kind::Struct(_)))
    }

    /// Schemas that need a named type of their own (struct, enum or union). `None`
    /// means that the schema maps to an existing type expression.
    fn named_kind(&mut self, s: &Value, ptr: &Pointer, name: &Name) -> Option<Kind> {
        // `unevaluatedProperties` judges the names that its branches and members leave. The run-time check sees the
        // value as it re-encodes, so the objects it contains keep the names that they do not declare.
        let unevaluated = s.keyword(Keyword::UnevaluatedProperties).is_some_and(|u| u != &Value::Bool(true));
        let keep = self.keep_unknown;
        self.keep_unknown |= unevaluated;
        let kind = self.own_kind(s, ptr, name);
        self.keep_unknown = keep;
        kind
    }

    /// [`Self::named_kind`] without the scope of `unevaluatedProperties`.
    fn own_kind(&mut self, s: &Value, ptr: &Pointer, name: &Name) -> Option<Kind> {
        let o = s.as_object()?;
        if has_ref_only(o) {
            return None;
        }
        let (types, _) = type_set(o);
        let non_null: Vec<&str> = types.iter().map(String::as_str).filter(|t| *t != "null").collect();
        if let Some(c) = typed_const(o) {
            return Some(Kind::Const(c.clone()));
        }
        if checked_scalar(o) {
            let base = self.scalar(o, ptr, name);
            return Some(Kind::Checked(Box::new(Checked { base, constraints: Constraints::own(s) })));
        }
        if let Some(Value::Object(u)) = self.sibling_union(o, ptr) {
            return self.union(&u, ptr, name);
        }
        if o.has(Keyword::OneOf) || o.has(Keyword::AnyOf) {
            return self.union(o, ptr, name);
        }
        if let Some(inner) = json_string_schema(o) {
            return Some(Kind::JsonText(self.ty(
                inner,
                &join(ptr, Keyword::ContentSchema.as_str()),
                &name.and(&Name::new("Content")),
            )));
        }
        // `properties` or `items` without `type`: they apply to objects or arrays only, and any other value is valid
        // too (2020-12 section 7.6.1). One variant stores the shape, `Other` the rest.
        if let Some(kind) = inferred_kind(o) {
            let mut union = self.multi_type(o, &[kind], ptr, name);
            if let Kind::Union(u) = &mut union {
                u.rest = true;
                u.mode = UnionMode::ByKind;
            }
            return Some(union);
        }
        // `if`/`then` on one property's constant is a tagged union in disguise.
        if let Some(Value::Object(u)) = conditional_union(o) {
            return self.union(&u, ptr, name);
        }
        if let Some(Value::Object(u)) = self.distributed_all_of(o, ptr) {
            return self.union(&u, ptr, name);
        }
        if o.has(Keyword::AllOf) {
            return self.all_of(o, ptr, name);
        }
        if let Some(ints) = int_enum_values(o) {
            self.check_enum_names(o, &ints, ptr);
            return Some(int_enum(o, &ints));
        }
        if let Some(Value::Array(values)) = o.keyword(Keyword::Enum) {
            let strings: Vec<&str> = json::strs(values).collect();
            let non_null_values = values.iter().filter(|v| !v.is_null()).count();
            if !strings.is_empty() && strings.len() == non_null_values && non_null.iter().all(|t| *t == "string") {
                return Some(str_enum(&strings));
            }
            if let Some(u) = values_union(o) {
                return self.union(&u, ptr, name);
            }
            return None;
        }
        if non_null.len() > 1 {
            return Some(self.multi_type(o, &non_null, ptr, name));
        }
        let is_object = non_null.first() == Some(&"object") || (non_null.is_empty() && o.has(Keyword::Properties));
        let patterned = struct_patterns(s).is_some();
        if is_object
            && (json::object(o, Keyword::Properties).is_some_and(|p| !p.is_empty()) || only_empty(o) || patterned)
        {
            return Some(Kind::Struct(self.object(o, ptr, name)));
        }
        None
    }

    /// Returns the type expression for a schema at `ptr`. `hint` gives the name of any inline type.
    pub(crate) fn ty(&mut self, s: &Value, ptr: &Pointer, hint: &Name) -> Ty {
        let Some(o) = s.as_object() else { return Ty::Leaf(Leaf::Any) };
        if self.depth > MAX_TYPE_DEPTH {
            // Its type accepts `null` too: the reserved type is the whole schema.
            if let Some(id) = self.by_ptr.get(ptr) {
                return Ty::Named(*id);
            }
            let id = self.reserve(hint, ptr);
            self.deferred.push((id, s.clone(), ptr.to_owned()));
            return Ty::Named(id);
        }
        let at = join(ptr, "x-rust-type");
        let inline_type = o.contains_key("x-rust-type") && !named_by_description(ptr);
        if inline_type && !self.diags.0.iter().any(|d| d.pointer == at) {
            let message = "Honig uses a type of yours only on a schema of `components/schemas`. Move it there";
            self.diags.warning(at, message);
        }
        let (_, nullable) = type_set(o);
        self.depth += 1;
        let base = self.ty_non_null(s, ptr, hint);
        self.depth -= 1;
        if nullable { base.option() } else { base }
    }

    fn ty_non_null(&mut self, s: &Value, ptr: &Pointer, hint: &Name) -> Ty {
        let Some(o) = s.as_object() else { return Ty::Leaf(Leaf::Any) };
        if let Some(r) = o.keyword(Keyword::Ref).and_then(Value::as_str) {
            if has_ref_only(o) {
                return self.ty_ref(r, ptr);
            }
            // `$ref` with sibling constraints. Treat it as allOf [ref, rest]. `unevaluated*` stays beside the
            // `allOf`: it sees what the reference evaluates too (2020-12 section 11.3).
            let mut rest = o.clone();
            rest.remove(Keyword::Ref.as_str());
            let mut merged = serde_json::Map::new();
            for k in [Keyword::UnevaluatedProperties, Keyword::UnevaluatedItems] {
                if let Some(v) = rest.remove(k.as_str()) {
                    merged.insert(k.as_str().to_owned(), v);
                }
            }
            let constraints: serde_json::Map<_, _> =
                rest.iter().filter(|(k, _)| !annotation(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
            let key = self.doc.local_pointer(r).map(|target| (target, Value::Object(constraints).to_string()));
            if let Some(id) =
                key.as_ref().and_then(|k| self.ref_with_siblings.get(k)).and_then(|at| self.by_ptr.get(at))
            {
                return Ty::Named(*id);
            }
            let all_of = serde_json::json!([{Keyword::Ref.as_str(): r}, Value::Object(rest)]);
            merged.insert(Keyword::AllOf.as_str().to_owned(), all_of);
            let merged = Value::Object(merged);
            if let Some(k) = &key {
                self.ref_with_siblings.insert(k.clone(), ptr.to_owned());
            }
            let ty = self.ty_non_null(&merged, ptr, hint);
            if let Some(k) = &key {
                self.ref_with_siblings.remove(k);
            }
            return ty;
        }
        // `anyOf: [{$ref: X}, {type: null}]` beside annotations is `X` that accepts `null`: the field says so, and no
        // alias of `X` is named after it.
        if let Some(r) = Self::nullable_ref(o) {
            return self.ty_ref(r, ptr);
        }
        if let Some(r) = o.keyword(Keyword::DynamicRef).and_then(Value::as_str) {
            // Bookended by more than one resource and not bound by a generic: it resolves in the dynamic scope,
            // somewhere a type cannot know. The run-time check judges the value.
            if self.dynamic_ref_varies(r) {
                return Ty::Leaf(Leaf::Any);
            }
            return self.ty_ref(r, ptr);
        }
        // Anything needing its own item becomes an inline named type.
        let name = hint.clone();
        if Self::needs_item(o) {
            if let Some(id) = self.by_ptr.get(ptr) {
                return Ty::Named(*id);
            }
            let id = self.reserve(&name, ptr);
            match self.named_kind(s, ptr, &self.defs[id.0].name.clone()) {
                Some(kind) => {
                    self.defs[id.0].doc = doc_of(s);
                    self.defs[id.0].deprecated = o.keyword(Keyword::Deprecated) == Some(&Value::Bool(true));
                    self.defs[id.0].kind = kind;
                    self.defs[id.0].own = self.constraints_at_ptr(s, ptr);
                    return Ty::Named(id);
                }
                None => {
                    // Not an item after all (e.g. single-branch union): drop the def.
                    let ty = self.scalar(o, ptr, hint);
                    self.defs[id.0].kind = Kind::Alias(ty.clone());
                    return ty;
                }
            }
        }
        self.scalar(o, ptr, hint)
    }

    /// Returns `X` of `anyOf: [{$ref: X}, {type: null}]` (or `oneOf`) when every other keyword only annotates.
    fn nullable_ref(o: &serde_json::Map<String, Value>) -> Option<&str> {
        let key = [Keyword::AnyOf, Keyword::OneOf].into_iter().find(|k| o.has(*k))?;
        if !o.keys().all(|k| k == key.as_str() || annotation(k)) {
            return None;
        }
        let [a, b] = o.keyword(key)?.as_array()?.as_slice() else { return None };
        let branch = if is_null_branch(a) {
            b
        } else if is_null_branch(b) {
            a
        } else {
            return None;
        };
        branch.as_object().filter(|b| has_ref_only(b))?.keyword(Keyword::Ref)?.as_str()
    }

    /// Returns whether a literal `default` can be written as a value of `t`. (scalars and enums through aliases)
    pub(crate) fn literal_type(&self, t: &Ty) -> bool {
        let t = unalias(&self.defs, t);
        // A nullable field's default that is not `null` is a literal of the type inside.
        if let Ty::Option(inner) = t {
            return self.literal_type(inner);
        }
        if let Ty::Named(id) = t {
            return match &self.defs[id.0].kind {
                Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) => true,
                // A default of a checked type is built without its checks: the test of the examples checks it.
                Kind::Checked(c) => self.literal_type(&c.base),
                Kind::Struct(_)
                | Kind::Union(_)
                | Kind::Alias(_)
                | Kind::Newtype(_)
                | Kind::JsonText(_)
                | Kind::Pending => false,
            };
        }
        matches!(
            t,
            Ty::Leaf(
                Leaf::Bool | Leaf::Int(_) | Leaf::F32 | Leaf::F64 | Leaf::Decimal | Leaf::Decimal128 | Leaf::String
            )
        )
    }

    fn needs_item(o: &serde_json::Map<String, Value>) -> bool {
        let patterned = struct_patterns(&Value::Object(o.clone())).is_some();
        if typed_const(o).is_some() || checked_scalar(o) || inferred_kind(o).is_some() || patterned {
            return true;
        }
        if o.has(Keyword::OneOf) || o.has(Keyword::AnyOf) || o.has(Keyword::AllOf) || json_string_schema(o).is_some() {
            return true;
        }
        let (types, _) = type_set(o);
        let non_null: Vec<&String> = types.iter().filter(|t| *t != "null").collect();
        if non_null.len() > 1 {
            return true;
        }
        if let Some(Value::Array(values)) = o.keyword(Keyword::Enum) {
            let integers = non_null.iter().all(|t| *t == "integer") && values.iter().all(|v| v.is_null() || v.is_i64());
            return values.iter().any(Value::is_string) || (integers && values.iter().any(Value::is_i64));
        }
        (json::object(o, Keyword::Properties).is_some_and(|p| !p.is_empty()) || only_empty(o))
            && non_null.first().is_none_or(|t| *t == "object")
    }

    /// Returns an array. That is a closed tuple, a fixed-length array or a `Vec`.
    fn array(&mut self, o: &serde_json::Map<String, Value>, ptr: &Pointer, hint: &Name) -> Ty {
        match (o.keyword(Keyword::PrefixItems), o.keyword(Keyword::Items)) {
            (Some(Value::Array(prefix)), Some(Value::Bool(false)))
                if !prefix.is_empty()
                    && prefix.len() <= MAX_TUPLE
                    && o.keyword(Keyword::MinItems).and_then(json::count).is_some_and(|m| m >= prefix.len() as u64) =>
            {
                let base = join(ptr, Keyword::PrefixItems.as_str());
                Ty::Tuple(
                    prefix
                        .iter()
                        .enumerate()
                        .map(|(i, s)| self.ty(s, &join(&base, &i.to_string()), &hint.numbered(i)))
                        .collect(),
                )
            }
            (None, Some(items)) => {
                let item = self.ty(items, &join(ptr, Keyword::Items.as_str()), &hint.and(&Name::new("Item")));
                match fixed_len(o) {
                    Some(n) => Ty::Array(Box::new(item), n),
                    None => Ty::Vec(Box::new(item)),
                }
            }
            _ => Ty::Vec(Box::new(Ty::Leaf(Leaf::Any))),
        }
    }

    /// Returns types that never need a named item.
    fn scalar(&mut self, o: &serde_json::Map<String, Value>, ptr: &Pointer, hint: &Name) -> Ty {
        let (types, _) = type_set(o);
        // Values of several kinds and no type for them all, such as `enum: [6, "foo", []]`: the first kind would refuse
        // the others. The run-time check judges the value (`untyped_values`).
        if types.iter().filter(|t| *t != "null").count() > 1 {
            return Ty::Leaf(Leaf::Any);
        }
        // `null` beside another type makes that type nullable. Alone it is the type: `type: null` allows only `null`.
        let t = types.iter().find(|t| *t != "null").or_else(|| types.first()).map(String::as_str);
        let format = o.keyword(Keyword::Format).and_then(Value::as_str).unwrap_or("");
        match t {
            Some("boolean") => Ty::Leaf(Leaf::Bool),
            Some("integer") => int_format(format).unwrap_or(Ty::Leaf(Leaf::Int(Int::I64))),
            // The registry lists the integer formats for `number` too.
            Some("number") if format == "float" => Ty::Leaf(Leaf::F32),
            // "A fixed point decimal number of unspecified precision and range". Its digits and never an f64.
            Some("number") if format == "decimal" => Ty::Leaf(Leaf::Decimal),
            Some("number") if format == "decimal128" => Ty::Leaf(Leaf::Decimal128),
            Some("number") => int_format(format).unwrap_or(Ty::Leaf(Leaf::F64)),
            // 3.0 `format: byte` is base64 like 3.1 `contentEncoding: base64`; 3.1 writes 3.0's `format: binary`
            // as a `contentMediaType` that is not text.
            Some("string")
                if format == "binary"
                    || format == "byte"
                    || o.keyword(Keyword::ContentEncoding).and_then(Value::as_str) == Some("base64")
                    || o.keyword(Keyword::ContentMediaType).and_then(Value::as_str).is_some_and(binary_media) =>
            {
                Ty::Leaf(Leaf::Binary)
            }
            Some("string") if o.keyword(Keyword::ContentEncoding).and_then(Value::as_str) == Some("base64url") => {
                Ty::Leaf(Leaf::Format(Format::Base64Url))
            }
            Some("string") => match string_format(format) {
                Some(f) => Ty::Leaf(Leaf::Format(f)),
                None => Ty::Leaf(Leaf::String),
            },
            Some("null") => Ty::Leaf(Leaf::Unit),
            Some("array") => self.array(o, ptr, hint),
            Some("object") | None => {
                if let Some(c) = o.keyword(Keyword::Const) {
                    return const_ty(c);
                }
                // One `patternProperties` schema and no other name allowed types every value; the key pattern is still
                // checked. An open map stores any value under a name that the pattern does not match.
                let single_pattern =
                    o.keyword(Keyword::PatternProperties).and_then(Value::as_object).filter(|p| p.len() == 1);
                if let Some((pat, schema)) = single_pattern.and_then(|p| p.iter().next())
                    && !o.has(Keyword::Properties)
                    && o.keyword(Keyword::AdditionalProperties) == Some(&Value::Bool(false))
                {
                    let at = join(&join(ptr, Keyword::PatternProperties.as_str()), pat);
                    return Ty::Map(Box::new(self.ty(schema, &at, &hint.and(&Name::new("Value")))));
                }
                // Beside `patternProperties`, `additionalProperties` applies to the names that no pattern matches: the
                // check judges each value.
                match o.keyword(Keyword::AdditionalProperties) {
                    Some(ap @ Value::Object(m)) if !m.is_empty() && !o.has(Keyword::PatternProperties) => {
                        let at = join(ptr, Keyword::AdditionalProperties.as_str());
                        Ty::Map(Box::new(self.ty(ap, &at, &hint.and(&Name::new("Value")))))
                    }
                    _ if t == Some("object") || o.has(Keyword::Properties) => Ty::Map(Box::new(Ty::Leaf(Leaf::Any))),
                    _ => Ty::Leaf(Leaf::Any),
                }
            }
            Some(_) => Ty::Leaf(Leaf::Any),
        }
    }

    fn ty_ref(&mut self, r: &str, at: &Pointer) -> Ty {
        let Some(target) = self.doc.local_pointer(r) else {
            self.diags.error(at, format!("`{r}` does not resolve"));
            return Ty::Leaf(Leaf::Any);
        };
        if let Some(id) = self.by_ptr.get(&target).copied() {
            // A named type that also accepts `null` (`type: [string, "null"]` or `null` among its `enum` values) is
            // declared without it. The reference carries it. So an optional field can tell `null` from absent.
            let accepts_null =
                pointer(&self.doc.root, &target).and_then(Value::as_object).is_some_and(|o| type_set(o).1);
            let alias = matches!(self.defs[id.0].kind, Kind::Alias(_));
            return if accepts_null && !alias { Ty::Named(id).option() } else { Ty::Named(id) };
        }
        if let Some(ty) = self.ptr_cache.get(&target) {
            return ty.clone();
        }
        if !self.in_progress.insert(target.clone()) {
            self.diags.warning(
                at,
                format!(
                    "`{r}` refers back to itself outside `components/schemas`: its value is not checked. Move it to \
                     `components/schemas`"
                ),
            );
            return Ty::Leaf(Leaf::Any);
        }
        let schema = pointer(&self.doc.root, &target).cloned().unwrap_or(Value::Bool(true));
        let hint = target.last_token();
        let ty = self.ty(&schema, &target, &Name::new(&hint));
        self.in_progress.remove(&target);
        self.ptr_cache.insert(target, ty.clone());
        ty
    }

    /// Returns where `$dynamicRef` `r` points statically, and its anchor name when the target bookends it: the target
    /// declares a `$dynamicAnchor` that `r` names (`#node`), or `r` is the pointer the `$id` pass wrote for a bookended
    /// reference.
    pub(crate) fn bookend(&self, r: &str) -> (Option<Pointer>, Option<String>) {
        let ptr = self.doc.local_pointer(r);
        let anchor = ptr
            .as_ref()
            .and_then(|p| pointer(&self.doc.root, p))
            .and_then(|t| t.keyword(Keyword::DynamicAnchor))
            .and_then(Value::as_str)
            .filter(|a| r.strip_prefix('#').is_some_and(|f| f.starts_with('/') || f == *a))
            .map(String::from);
        (ptr, anchor)
    }

    /// Follows `$ref`s to the schema object they point at.
    fn deref(&self, s: &Value) -> Option<(Value, Pointer)> {
        self.doc.follow_refs(s.clone(), Pointer::root(), |_, _| {})
    }

    /// Finishes the space: resolves placeholders, checks the defaults of fields and breaks cycles with `Box`.
    pub(crate) fn finish(mut self) -> TypeSpace {
        self.fill_deferred();
        let (subschemas, subschema_names) = self.build_subschemas();
        for (at, why) in std::mem::take(self.unchecked.get_mut()) {
            self.diags
                .warning(at, format!("generated code does not check this schema: {why}. Check them in your code"));
        }
        for d in &mut self.defs {
            if matches!(d.kind, Kind::Pending) {
                d.kind = Kind::Alias(Ty::Leaf(Leaf::Any));
            }
        }
        // A reference to a nullable schema that was still being built is wrapped in `Option`. One that became an alias
        // of an `Option` accepts `null` itself, as it does when built first.
        let nullable: Vec<bool> = self.defs.iter().map(|d| matches!(d.kind, Kind::Alias(Ty::Option(_)))).collect();
        for d in &mut self.defs {
            super::cycles::map_kind(&mut d.kind, &|t| unwrap_nullable(t, &nullable));
        }
        by_kind_when_known(&mut self.defs);
        self.check_defaults();
        let mut space = TypeSpace::new(self.defs);
        space.subschemas = subschemas;
        space.subschema_names = subschema_names;
        break_cycles(&mut space);
        space
    }
}

/// Replaces each `Option` of a named alias of an `Option` in `ty` with the alias.
fn unwrap_nullable(ty: &mut Ty, nullable: &[bool]) {
    if let Ty::Option(inner) = ty
        && let Ty::Named(id) = **inner
        && nullable.get(id.0).copied().unwrap_or_default()
    {
        *ty = Ty::Named(id);
    }
    ty.children_mut().iter_mut().for_each(|t| unwrap_nullable(t, nullable));
}

impl Builder<'_> {
    /// Builds the type of each queued schema, with its constraints. A schema inside one may queue more.
    /// Fills the types of the schemas that were nested too deep to type where they are, each from no depth. Filling
    /// one may defer more.
    fn fill_deferred(&mut self) {
        let depth = std::mem::take(&mut self.depth);
        while let Some((id, schema, ptr)) = self.deferred.pop() {
            self.fill(id, &schema, &ptr);
        }
        self.depth = depth;
    }

    fn build_subschemas(&mut self) -> (Vec<(Ty, Constraints)>, Vec<Name>) {
        let (mut built, mut names) = (vec![], vec![]);
        // Such a type judges the whole value: its objects keep the names that they do not declare, which its checks may
        // need (`required` of an undeclared name).
        let keep = std::mem::replace(&mut self.keep_unknown, true);
        loop {
            // The borrow ends here: building the type may queue more.
            let next = self.subschemas.borrow().get(built.len()).cloned();
            let Some((schema, at, named)) = next else { break };
            let ptr = at.as_ref().unwrap_or(&named);
            let name = self.subschema_name(&named);
            let ty = self.ty(&schema, ptr, &name);
            names.push(name);
            self.fill_deferred();
            let c = match &at {
                Some(p) => self.constraints_at_ptr(&schema, p),
                None => self.constraints(&schema, &named),
            };
            built.push((ty, c));
        }
        self.keep_unknown = keep;
        (built, names)
    }
}

#[cfg(test)]
mod tests;
