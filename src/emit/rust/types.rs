//! `types.rs`: one Rust item per `TypeDef` built as a syntax tree.

use std::cell::Cell;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::BTreeMap;

use super::builder::{Builder, Member, Start};
use super::syntax::{doc_opt, has_float, holds, ident, is_unit_ty, lit, ty};
use super::{Entry, ItemKind, Part};

use crate::emit::rust::names::{pascal, pascal_with, snake, type_name};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{pascal_ident, snake_ident, type_ident};
use crate::ir::names::{Name, shortest_first};
use crate::ir::types::{
    Branch, Checked, Constraints, Field, Format, Kind, Leaf, NodeType, Presence, Struct, Ty, TypeDef, TypeId,
};

pub(crate) mod access;
pub(crate) mod defaults;
mod enums;
mod from_request;

pub(super) use defaults::default_expr;
use defaults::{const_default, field_default, is_arg, is_unit, struct_default, unit_value};
use enums::{one_of, reads_added, str_enum, union};

/// Returns `types.rs`. A type spelt out twice is declared once and the others are `pub type` aliases of it
/// ([`aliases`]).
pub(super) fn emit(
    api: &crate::ir::Api,
    space: &Space<'_>,
    aliases: &BTreeMap<TypeId, TypeId>,
    opts: &crate::emit::Options,
) -> Vec<Part> {
    // Whether any body travels as XML.
    let xml = api
        .http
        .operations
        .iter()
        .flat_map(crate::ir::http::Operation::contents)
        .any(|c| c.kind == crate::ir::media::MediaKind::Xml);
    let (extra, binary) = (opts.rust.derives.as_slice(), opts.rust.binary);
    let mut items = vec![];
    // The index into `items` where the items of each type start, and its entry.
    let mut starts = vec![];
    let mut builders = vec![];
    // Whether a builder refers to a generated type: then the module imports `types`.
    let mut builders_name_types = false;
    for (id, def) in space.types.iter() {
        let name = type_ident(&def.name);
        starts.push((items.len(), entry(def, &name, aliases.contains_key(&id))));
        if let Some(path) = &def.rust_type {
            external(&mut items, def, path);
            continue;
        }
        let doc = doc_opt(space.types.get(id).doc.as_deref());
        if let Some(&first) = aliases.get(&id) {
            let first = type_ident(&space.types.get(first).name);
            // A unit struct is a value too: `use` brings in both, where `type` brings in only the type.
            if matches!(def.kind, Kind::Const(_)) {
                items.push(quote! { #doc pub use #first as #name; });
            } else {
                items.push(quote! { #doc pub type #name = #first; });
            }
            continue;
        }
        let first = items.len();
        // Extra derives from the settings and `deprecated` go on the declaration of the type: inside the body of an
        // object's macro, else on its first item.
        let derive = extra_derives(def, extra);
        let deprecated = def.deprecated.then(|| quote!(#[deprecated]));
        let attrs = quote!(#derive #deprecated);
        match &def.kind {
            Kind::Struct(s) => {
                structure(&mut items, &doc, space, id, s, &attrs);
                if space.builds(id) {
                    builders.push(builder(space, &name, &name, s));
                    builders_name_types |= names_types(space, s);
                }
                if xml {
                    items.push(xml_shape(space, def, s));
                }
            }
            Kind::StrEnum(values) => str_enum(&mut items, &doc, def, values),
            Kind::IntEnum(values) => int_enum(&mut items, &doc, def, values),
            Kind::Const(value) => constant(&mut items, &doc, def, value),
            Kind::Checked(c) => {
                checked_type(&mut items, &doc, space, id, def, c);
                if space.builds(id)
                    && let Some((b, names_types)) = checked_builder(space, &name, c)
                {
                    builders.push(b);
                    builders_name_types |= names_types;
                }
            }
            Kind::Union(u) => union(&mut items, &doc, space, space.cyclic(id), def, u),
            Kind::Alias(t) => {
                let t = ty(space, t, false);
                items.push(quote! { #doc pub type #name = #t; });
            }
            Kind::JsonText(t) => json_string(&mut items, &doc, space, def, t),
            Kind::Newtype(t) => {
                newtype(&mut items, &doc, space, id, def, t);
            }
            Kind::Pending => {}
        }
        if !matches!(def.kind, Kind::Struct(_))
            && let Some(item) = items.get_mut(first)
        {
            *item = quote!(#attrs #item);
        }
        items.extend(from_request::from_request(space, id));
    }
    // A library exports the constructors. A binary may build a type only by decoding it.
    let header = binary.then(|| quote!(#![allow(dead_code, reason = "a binary may build none of the types by hand")]));
    let builders = builders_mod(&builders, builders_name_types);
    parts(quote!(#header), items, starts, quote!(#builders))
}

/// Splits `items` into one part per type, from its start to the next, between the `header` and the `builders`.
fn parts(
    header: TokenStream,
    items: Vec<TokenStream>,
    starts: Vec<(usize, Option<Entry>)>,
    builders: TokenStream,
) -> Vec<Part> {
    let mut parts = vec![(None, header)];
    let mut items = items.into_iter();
    let ends: Vec<usize> = starts.iter().skip(1).map(|(start, _)| *start).chain([usize::MAX]).collect();
    for ((start, entry), end) in starts.into_iter().zip(ends) {
        parts.push((entry, items.by_ref().take(end.saturating_sub(start)).collect()));
    }
    parts.push((None, builders));
    parts
}

/// The entry of the items of `def`. None for your own type or a constant twin, which `use` brings in. Another twin is
/// an alias of the first.
fn entry(def: &TypeDef, name: &proc_macro2::Ident, twin: bool) -> Option<Entry> {
    let kind = match (&def.rust_type, twin) {
        (Some(_), _) => return None,
        (None, true) if matches!(def.kind, Kind::Const(_)) => return None,
        (None, true) => ItemKind::Alias,
        (None, false) => item_kind(&def.kind)?,
    };
    Some(Entry { name: name.to_string(), kind, pointer: def.pointer.clone() })
}

/// The kind of the items of a type, or `None` for a type that emits none.
fn item_kind(kind: &Kind) -> Option<ItemKind> {
    Some(match kind {
        Kind::Struct(_) | Kind::Const(_) => ItemKind::Struct,
        Kind::StrEnum(_) | Kind::IntEnum(_) => ItemKind::Enum,
        Kind::Union(_) => ItemKind::Union,
        Kind::Alias(_) => ItemKind::Alias,
        Kind::Newtype(_) | Kind::JsonText(_) | Kind::Checked(_) => ItemKind::Newtype,
        Kind::Pending => return None,
    })
}

/// Inlines types declared as an alias of an identical earlier one (one inline schema per operation): index to the
/// first. A schema of `components/schemas` is never one, nor does an inline one alias it.
/// A twin with derives of its own or a deprecation keeps its own declaration.
pub(super) fn aliases(space: &Space<'_>, extra: &[(String, Vec<String>)]) -> BTreeMap<TypeId, TypeId> {
    let mut twins = twins(space);
    twins.retain(|&id, _| extra_derives(space.types.get(id), extra).is_none() && !space.types.get(id).deprecated);
    twins
}

/// Returns each union variant to box, as the index of the union and of the variant: the largest, while it is far
/// larger than the next (`clippy::large_enum_variant`). A boxed variant is one pointer wide.
pub(super) fn boxed_variants(space: &Space<'_>) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for (i, def) in space.types.defs.iter().enumerate() {
        let Kind::Union(u) = &def.kind else { continue };
        let sizes: Vec<(usize, Option<usize>)> = u
            .variants
            .iter()
            .map(|v| {
                let size = space.approx_size(&v.ty);
                (size, (!matches!(v.ty, Ty::Indirect(_))).then_some(size))
            })
            .collect();
        out.extend(super::syntax::box_plan(&sizes).into_iter().enumerate().filter(|(_, b)| *b).map(|(v, _)| (i, v)));
    }
    out
}

/// Returns a better name for the type that its twins alias: the longest ending of two words or more that most twins'
/// names share. `<Operation>Ok` envelopes that each spell out `usage` alias `OkUsage` and not the name of the first one
/// built. Bigger groups pick first. A name another type has is skipped for the next ending. When one twin is just those
/// words it is the schema they all repeat, so the group keeps its name.
pub(super) fn shared_names(space: &Space<'_>, aliases: &BTreeMap<TypeId, TypeId>) -> Vec<(TypeId, Name)> {
    let types = space.types;
    let mut groups: BTreeMap<TypeId, Vec<TypeId>> = BTreeMap::new();
    for (&twin, &first) in aliases {
        groups.entry(first).or_insert_with(|| vec![first]).push(twin);
    }
    let mut taken = space.types.name_keys();
    let mut out = vec![];
    let mut groups: Vec<(TypeId, Vec<TypeId>)> = groups.into_iter().collect();
    groups.sort_by_key(|(first, members)| (std::cmp::Reverse(members.len()), *first));
    for (first, members) in groups {
        let words: Vec<&[String]> = members.iter().map(|&id| types.get(id).name.words()).collect();
        // Every ending of two words or more, with how many twins end with it.
        let mut endings: BTreeMap<&[String], usize> = BTreeMap::new();
        for w in &words {
            for k in 2..=w.len() {
                *endings.entry(&w[w.len() - k..]).or_default() += 1;
            }
        }
        // The longest ending that most twins share. One word (`Key`, `Role`) says too little to stand for them.
        let mut endings: Vec<(&[String], usize)> = endings.into_iter().filter(|(_, n)| n * 2 > members.len()).collect();
        endings.sort_by_key(|(e, n)| std::cmp::Reverse((e.len(), *n)));
        let mine = |name: &Name| {
            name.key() == types.get(first).name.key()
                || members.iter().any(|&id| types.get(id).name.key() == name.key())
        };
        let Some(name) =
            endings.iter().map(|(e, _)| Name::new(&e.join("_"))).find(|n| mine(n) || !taken.contains(&n.key()))
        else {
            continue;
        };
        // A twin that is just those words is the schema the others repeat: it is not renamed.
        if mine(&name) {
            continue;
        }
        taken.insert(name.key());
        out.push((first, name));
    }
    out
}

/// Maps each inline type identical to another one in the same role (the last word of their names) to the one of them
/// with the shortest name, then the first in order. Two types are identical when their kinds are.
/// References to twins resolve to that one. So a struct of twin enums is a twin too. Repeated until nothing changes.
fn twins(space: &Space<'_>) -> BTreeMap<TypeId, TypeId> {
    // Where each type points: itself, or the twin that is kept. An index per lookup: every reference of every type
    // is looked up on every pass.
    let defs = &space.types.defs;
    let ids: Vec<TypeId> = space.types.iter().map(|(id, _)| id).collect();
    let mut first: Vec<usize> = (0..defs.len()).collect();
    // The type that each request copy was made from.
    let mut base_of: Vec<Option<usize>> = vec![None; defs.len()];
    for (base, request) in space.types.request_of.iter().enumerate() {
        if let Some(request) = request {
            base_of[request.index()] = Some(base);
        }
    }
    let last_word = |i: usize| defs[i].name.words().last().cloned().unwrap_or_default();
    // The key of each type with its hash, and the types it refers to. A pass computes again only the keys of the types
    // that refer to one whose first changed in the pass before: the others are the same text.
    let mut keys: Vec<Option<(u64, String)>> = vec![None; defs.len()];
    let mut refers: Vec<Vec<usize>> = vec![vec![]; defs.len()];
    let mut changed: Option<Vec<bool>> = None;
    loop {
        for (i, def) in defs.iter().enumerate() {
            // A schema of `components/schemas` is its own type: `Kind` and `Mode` may both be `enum: [0, 1]`.
            if def.component || def.rust_type.is_some() || matches!(def.kind, Kind::Pending | Kind::Alias(_)) {
                continue;
            }
            if changed.as_ref().is_some_and(|c| !refers[i].iter().any(|&r| c[r])) {
                continue;
            }
            let reached = std::cell::RefCell::new(vec![]);
            // References to a twin resolve to the twin that is kept.
            let canon = |id: TypeId| {
                reached.borrow_mut().push(id.index());
                first.get(id.index()).map_or(id, |&f| ids[f])
            };
            // The last word of the name is the role (`type`, `usage`, `Ok`): twins with different roles stay apart, so
            // an order's `type` does not merge with a user's `status` although both are `enum: [0, 1]`. A request copy
            // has the role of the type it was made from: every one of them ends with `Request`.
            let role = base_of[i].map_or_else(|| last_word(i), |base| format!("{} request", last_word(base)));
            // A lenient type stores what the server added (`Other`), so it is no twin of a strict one.
            let key = format!("{:?}|{:?}|{}|{role}", canonical_kind(&def.kind, &canon), def.xml, def.lenient);
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&key, &mut hasher);
            keys[i] = Some((std::hash::Hasher::finish(&hasher), key));
            refers[i] = reached.into_inner();
        }
        // Keys by their hash first: keys are long and share a long start, so ordering them by text compares that start
        // again on every step down the map. The text still decides which keys are equal.
        // Of each set of twins the one with the shortest name, then the first in order, is kept: the order of the
        // description decides none.
        let mut seen: BTreeMap<u64, Vec<(&str, Vec<usize>)>> = BTreeMap::new();
        for (i, (hash, key)) in keys.iter().enumerate().filter_map(|(i, k)| Some((i, k.as_ref()?))) {
            let bucket = seen.entry(*hash).or_default();
            match bucket.iter_mut().find(|(k, _)| k == key) {
                Some((_, set)) => set.push(i),
                None => bucket.push((key, vec![i])),
            }
        }
        let mut next: Vec<usize> = (0..first.len()).collect();
        for set in seen.values().flatten().map(|(_, set)| set) {
            let kept = set.iter().copied().min_by_key(|&i| shortest_first(&defs[i].name.key())).unwrap_or_default();
            for &i in set {
                next[i] = kept;
            }
        }
        if next == first {
            return first
                .into_iter()
                .enumerate()
                .filter(|(i, twin)| i != twin)
                .map(|(i, twin)| (ids[i], ids[twin]))
                .collect();
        }
        changed = Some(next.iter().zip(&first).map(|(n, f)| n != f).collect());
        first = next;
    }
}

/// Returns `kind` with every named type it refers to mapped through `canon`.
fn canonical_kind(kind: &Kind, canon: &dyn Fn(TypeId) -> TypeId) -> Kind {
    let mut kind = kind.clone();
    match &mut kind {
        Kind::Struct(s) => {
            for f in &mut s.fields {
                f.ty = canonical_ty(&f.ty, canon);
            }
            if let Some(a) = &mut s.additional {
                *a = canonical_ty(a, canon);
            }
            for (_, t, _) in &mut s.patterns {
                *t = canonical_ty(t, canon);
            }
        }
        Kind::Union(u) => {
            for v in &mut u.variants {
                v.ty = canonical_ty(&v.ty, canon);
            }
        }
        Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => *t = canonical_ty(t, canon),
        Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Checked(_) | Kind::Pending => {}
    }
    kind
}

/// Returns `t` with every named type mapped through `canon`.
fn canonical_ty(t: &Ty, canon: &dyn Fn(TypeId) -> TypeId) -> Ty {
    fn canonical(t: &mut Ty, canon: &dyn Fn(TypeId) -> TypeId) {
        if let Ty::Named(id) = t {
            *id = canon(*id);
        }
        t.children_mut().iter_mut().for_each(|x| canonical(x, canon));
    }
    let mut out = t.clone();
    canonical(&mut out, canon);
    out
}

/// Does the checked integer `c` convert into a `usize`? Only when its bounds keep it from 0 to `u16::MAX`.
fn converts_into_usize(kind: Base, c: &Checked) -> bool {
    kind == Base::Int && super::checks::within_u16(&c.base, &c.constraints)
}

/// The base of a checked newtype as its impls tell it apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    Str,
    Int,
    Float,
    Decimal,
    /// Any other base, or keywords checked on the whole value (`if`, `not`, ...): its checks are those of `checks`.
    Other,
}

impl Base {
    /// Returns how the checked type `c` is written.
    const fn of(c: &Checked) -> Self {
        match &c.base {
            Ty::Leaf(Leaf::String) => Self::Str,
            Ty::Leaf(Leaf::F32 | Leaf::F64) => Self::Float,
            Ty::Leaf(Leaf::Decimal | Leaf::Decimal128) => Self::Decimal,
            Ty::Leaf(Leaf::Int(_)) => Self::Int,
            Ty::Leaf(_)
            | Ty::Named(_)
            | Ty::Vec(_)
            | Ty::Array(..)
            | Ty::Tuple(_)
            | Ty::Map(_)
            | Ty::Option(_)
            | Ty::Indirect(_) => Self::Other,
        }
    }
}

/// Emits `x-rust-type` as `pub type Name = your::Type;`. Its constraints are yours to keep.
fn external(items: &mut Vec<TokenStream>, def: &TypeDef, path: &str) {
    let name = type_ident(&def.name);
    let doc = doc_opt(def.doc.as_deref());
    let ty = super::syntax::path(path);
    items.push(quote! {
        #doc
        pub type #name = #ty;
    });
    // The limits of the schema run on the JSON value before your type parses it.
    let limits = def.own.limits();
    if limits != Constraints::default() {
        let check = format_ident!("{}", pascal_with(&def.name, "Limits"));
        let checks = super::checks::json_checks(&limits, &quote!(json));
        items.push(quote! {
            #[derive(Debug, Clone, Copy)]
            pub struct #check;
            impl ::honig::__private::formats::Check for #check {
                fn check(json: &serde_json::Value) -> Result<(), ::honig::BuildError> {
                    ::honig::__private::collect_violations(|out| { #checks })
                }
            }
        });
    }
}

/// Returns `#[derive(...)]` for the extra derives in the settings of `def` (`*` and its
/// name). Those that the generator already derives for its kind are left out.
fn extra_derives(def: &TypeDef, derives: &[(String, Vec<String>)]) -> Option<TokenStream> {
    let serde = ["Serialize", "Deserialize"];
    let builtin: Vec<&str> = match &def.kind {
        Kind::Struct(_) | Kind::Newtype(_) | Kind::JsonText(_) => {
            [&enums::DATA[..], &["Eq", "Default"], &serde].concat()
        }
        Kind::StrEnum(_) | Kind::IntEnum(_) => [&enums::PLAIN[..], &serde].concat(),
        Kind::Union(_) => [&enums::DATA[..], &["Eq"], &serde].concat(),
        Kind::Const(_) => [&enums::PLAIN[..], &["Default"], &serde].concat(),
        Kind::Alias(_) | Kind::Checked(_) | Kind::Pending => return None,
    };
    let mut paths: Vec<&str> = vec![];
    for (key, list) in derives {
        if key == "*" || *key == type_name(&def.name) {
            for p in list {
                let last = p.rsplit("::").next().unwrap_or(p);
                if !builtin.contains(&last) && !paths.contains(&p.as_str()) {
                    paths.push(p);
                }
            }
        }
    }
    (!paths.is_empty()).then(|| {
        let paths = paths.iter().map(|p| super::syntax::path(p));
        quote!(#[derive(#(#paths),*)])
    })
}

/// Returns `impl ::honig::__private::XmlShape`: element names and how each property maps to XML.
fn xml_shape(space: &Space<'_>, def: &TypeDef, s: &Struct) -> TokenStream {
    let n = type_ident(&def.name);
    let name = lit(def.xml.name.as_deref().unwrap_or(&pascal(&def.name)));
    let namespace = lit(def.xml.namespace.as_deref().unwrap_or(""));
    let prefix = lit(def.xml.prefix.as_deref().unwrap_or(""));
    let fields = s.fields.iter().map(|f| {
        let (inner, list) = xml_inner(space, &f.ty);
        let elem = f.xml.name.as_deref().unwrap_or(&f.wire);
        let item = f.xml.item.as_deref().unwrap_or(elem);
        let node = f.xml.node;
        let wrapped = list && node == Some(NodeType::Element);
        let attribute = node == Some(NodeType::Attribute);
        let text = node == Some(NodeType::Text);
        let cdata = node == Some(NodeType::Cdata);
        // `nodeType: none` on an array means no wrapper (an unwrapped list):
        // only an object's fields sit inline in the parent.
        let inline = !list && node == Some(NodeType::None);
        let required = f.required;
        // An omitted attribute of a property that may be `null` decodes as `null`; an empty element of a free-form
        // object as `{}`.
        let nullable = f.ty.is_option();
        let object = matches!(inner, Ty::Map(_));
        let child = if let Ty::Named(id) = inner
            && matches!(space.types.get(*id).kind, Kind::Struct(_))
        {
            let c = type_ident(&space.types.get(*id).name);
            Some(quote!(child: Some(<#c as ::honig::__private::XmlShape>::xml),))
        } else {
            None
        };
        // Only what differs from `XmlField::new(wire)`.
        let text_of = |field: &str, v: &str, default: &str| (v != default).then(|| (ident(field), lit(v)));
        let texts = [
            text_of("name", elem, &f.wire),
            text_of("prefix", f.xml.prefix.as_deref().unwrap_or(""), ""),
            text_of("item", item, &f.wire),
        ];
        let texts = texts.into_iter().flatten().map(|(k, v)| quote!(#k: #v,));
        // One place: an attribute or the text wins over the rest, as the runtime reads them.
        let placement = [
            (attribute, "Attribute"),
            (text, "Text"),
            (cdata, "Cdata"),
            (inline, "Inline"),
            (wrapped, "Wrapped"),
            (list, "List"),
        ]
        .into_iter()
        .find_map(|(on, place)| on.then(|| ident(place)))
        .map(|place| quote!(placement: ::honig::__private::Placement::#place,));
        let flags = [("required", required), ("nullable", nullable), ("object", object)];
        let flags = flags.into_iter().filter(|(_, on)| *on).map(|(k, _)| {
            let k = ident(k);
            quote!(#k: true,)
        });
        let set: Vec<TokenStream> = texts.chain(placement).chain(flags).chain(child).collect();
        let wire = lit(&f.wire);
        if set.is_empty() {
            quote!(::honig::__private::XmlField::new(#wire))
        } else {
            quote!(::honig::__private::XmlField { #(#set)* ..::honig::__private::XmlField::new(#wire) })
        }
    });
    quote! {
        impl ::honig::__private::XmlShape for #n {
            fn xml() -> &'static ::honig::__private::XmlNode {
                static NODE: ::honig::__private::XmlNode = ::honig::__private::XmlNode {
                    name: #name,
                    namespace: #namespace,
                    prefix: #prefix,
                    fields: &[#(#fields),*],
                };
                &NODE
            }
        }
    }
}

/// Returns the element type of a property and whether it is a list. This looks through
/// `Option`, `Box` and aliases.
fn xml_inner<'a>(space: &Space<'a>, t: &'a Ty) -> (&'a Ty, bool) {
    let mut list = false;
    let end = t.follow(|t| {
        if let Ty::Option(x) | Ty::Indirect(x) = t {
            Some(x)
        } else if let (Ty::Vec(x) | Ty::Array(x, _), false) = (t, list) {
            list = true;
            Some(x)
        } else if let Ty::Named(id) = t
            && let Kind::Alias(x) = &space.types.get(*id).kind
        {
            Some(x)
        } else {
            None
        }
    });
    (end.unwrap_or_else(|last| last), list)
}

/// Returns `impl Default`. Spec defaults go through their functions. A required unit struct is its value, `Unit {}`.
/// The rest is empty.
fn default_impl(space: &Space<'_>, name: &proc_macro2::Ident, s: &Struct, extra: &proc_macro2::Ident) -> TokenStream {
    let inits = s.fields.iter().map(|f| {
        let (n, t) = (snake_ident(&f.name), field_ty(space, f));
        if field_default(space, f).is_some() {
            let fun = format_ident!("default_{}", snake(&f.name));
            quote!(#n: Self::#fun(),)
        } else if is_unit(space, f) {
            let value = unit_value(space, f, &t);
            quote!(#n: #value,)
        } else {
            quote!(#n: <#t>::default(),)
        }
    });
    let extra_init = extra_inits(s, extra);
    quote! {
        impl Default for #name {
            fn default() -> Self { Self { #(#inits)* #extra_init } }
        }
    }
}

/// Returns `#[derive(...)]` with `Eq` whenever no float is reachable, and the serde traits of `id` ([`Space::sides`]).
fn derives(space: &Space<'_>, id: TypeId, default: bool) -> TokenStream {
    let eq = (!has_float(space, &Ty::Named(id))).then(|| quote!(Eq,));
    let default = default.then(|| quote!(Default,));
    let data = enums::data();
    let serde = space.sides(id).traits();
    quote!(#[derive(#(#data,)* #eq #default #(serde::#serde),*)])
}

/// Returns one field of `::honig::object!`: its kind, its name and its type, with the serde attributes that its kind
/// does not imply (a rename, a spec default, a reader of a library format).
fn field(space: &Space<'_>, f: &Field, owner: &str) -> TokenStream {
    let doc = doc_opt(f.doc.as_deref());
    let doc = if f.deprecated { quote!(#doc #[deprecated]) } else { doc };
    let name = snake_ident(&f.name);
    // serde already uses the field name (a raw `r#type` as `type`).
    let wire = lit(&f.wire);
    let rename = (f.wire != snake(&f.name)).then(|| quote!(#[serde(rename = #wire)]));
    // A library type that accepts more than its format allows gets its text checked first. `wrap` wraps it as the
    // field's own type does: `Option`, `::honig::Nullable` or itself.
    let checked = |t: &Ty, wrap: &str| {
        holds_text(space, t).map(|h| {
            let h = if wrap.is_empty() { h } else { format!("::honig::__private::formats::{wrap}<{h}>") };
            let read = lit(&format!("::honig::__private::formats::read::<_, _, {h}>"));
            quote!(deserialize_with = #read)
        })
    };
    let plain = |attrs: TokenStream| {
        let t = field_ty(space, f);
        quote! { #doc #rename #[serde(#attrs)] pub #name: #t, }
    };
    if field_default(space, f).is_some() {
        let fun = lit(&format!("{owner}::default_{}", snake(&f.name)));
        let read = checked(&f.ty, "").map(|r| quote!(, #r));
        return plain(quote!(default = #fun #read));
    }
    if f.required && space.types.nullable(&f.ty).is_some() {
        // serde decodes a missing `Option` as `None`: its own deserializer makes the property required again.
        let read =
            checked(&f.ty, "").unwrap_or_else(|| quote!(deserialize_with = "::honig::__private::required_nullable"));
        return plain(read);
    }
    if f.required {
        if let Some(read) = checked(&f.ty, "") {
            return plain(read);
        }
        let t = ty(space, &f.ty, false);
        return quote! { #doc #rename pub #name: #t, };
    }
    if let Some(inner) = space.types.nullable(&f.ty) {
        if let Some(read) = checked(inner, "OrNull") {
            return plain(quote!(default, skip_serializing_if = "::honig::Nullable::is_absent", #read));
        }
        return plain(quote!(default, skip_serializing_if = "::honig::Nullable::is_absent"));
    }
    if f.presence == Presence::NullAsAbsent {
        // serde's own `Option`: `null` and absent both decode as `None`.
        if let Some(read) = checked(&f.ty, "NullAsNone") {
            return plain(quote!(default, skip_serializing_if = "Option::is_none", #read));
        }
        return plain(quote!(default, skip_serializing_if = "Option::is_none"));
    }
    // `null` is no value of a property that is not nullable whether it is absent or not.
    if let Some(read) = checked(&f.ty, "AbsentAsNone") {
        return plain(quote!(default, skip_serializing_if = "Option::is_none", #read));
    }
    plain(quote!(default, skip_serializing_if = "Option::is_none", deserialize_with = "::honig::__private::not_null"))
}

/// Returns [`holds`] as the text of a `deserialize_with` path. It is paths, generics and numbers: no space is needed.
fn holds_text(space: &Space<'_>, t: &Ty) -> Option<String> {
    holds(space, t).map(|h| h.to_string().replace(' ', ""))
}

/// Returns the empty undeclared-properties map.
fn no_extra(extra: &proc_macro2::Ident) -> TokenStream {
    quote!(#extra: std::collections::BTreeMap::new(),)
}

/// Returns the Rust type of a struct field. It is its own when required or defaulted. Otherwise it is `Option` or
/// `::honig::Nullable` when it also accepts `null`.
fn field_ty(space: &Space<'_>, f: &Field) -> TokenStream {
    field_ty_in(space, f, false)
}

/// Returns [`field_ty`] with named types as `types::Name` when `qualify`.
fn field_ty_in(space: &Space<'_>, f: &Field, qualify: bool) -> TokenStream {
    if f.required || field_default(space, f).is_some() {
        return ty(space, &f.ty, qualify);
    }
    match space.types.nullable(&f.ty) {
        Some(inner) => {
            let inner = ty(space, inner, qualify);
            quote!(::honig::Nullable<#inner>)
        }
        None => {
            let t = ty(space, &f.ty, qualify);
            quote!(Option<#t>)
        }
    }
}

/// Returns the fields that store the `patternProperties` of `s` ([`Struct::patterns`]) and the names that no pattern
/// matches, with the functions that decode each from the undeclared names. Empty without patterns.
fn pattern_fields(
    space: &Space<'_>,
    s: &Struct,
    name: &proc_macro2::Ident,
    extra: &proc_macro2::Ident,
) -> (TokenStream, TokenStream) {
    if s.patterns.is_empty() {
        return (TokenStream::new(), TokenStream::new());
    }
    let patterns: Vec<proc_macro2::Literal> = s.patterns.iter().map(|(p, _, _)| lit(p)).collect();
    let (mut fields, mut readers) = (vec![], vec![]);
    for (i, (_, t, _)) in s.patterns.iter().enumerate() {
        let (field, t) = (super::syntax::pattern_field(s, i), ty(space, t, false));
        let read = format_ident!("read_{field}");
        let path = lit(&format!("{name}::{read}"));
        fields.push(quote! {
            #[serde(flatten, deserialize_with = #path)]
            pub #field: std::collections::BTreeMap<String, #t>,
        });
        readers.push(quote! {
            #[doc(hidden)]
            pub fn #read<'de, D: serde::Deserializer<'de>>(
                d: D,
            ) -> Result<std::collections::BTreeMap<String, #t>, D::Error> {
                ::honig::__private::pattern_entries(d, &[#(#patterns),*], #i)
            }
        });
    }
    let read = format_ident!("read_{extra}");
    let path = lit(&format!("{name}::{read}"));
    let (t, body) = match &s.additional {
        Some(t) => {
            let t = ty(space, t, false);
            (
                quote!(std::collections::BTreeMap<String, #t>),
                quote!(::honig::__private::other_entries(d, &[#(#patterns),*])),
            )
        }
        None => {
            (quote!(::honig::__private::Closed), quote!(::honig::__private::no_other_entries(d, &[#(#patterns),*])))
        }
    };
    fields.push(quote! {
        #[serde(flatten, deserialize_with = #path)]
        pub #extra: #t,
    });
    readers.push(quote! {
        #[doc(hidden)]
        pub fn #read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<#t, D::Error> {
            #body
        }
    });
    (quote!(#(#fields)*), quote!(impl #name { #(#readers)* }))
}

/// Returns the empty values of the fields of `s` that store undeclared names.
fn extra_inits(s: &Struct, extra: &proc_macro2::Ident) -> Option<TokenStream> {
    if s.patterns.is_empty() {
        return s.additional.is_some().then(|| no_extra(extra));
    }
    let maps = (0..s.patterns.len()).map(|i| super::syntax::pattern_field(s, i));
    let other = if s.additional.is_some() {
        quote!(std::collections::BTreeMap::new())
    } else {
        quote!(::honig::__private::Closed)
    };
    Some(quote!(#(#maps: std::collections::BTreeMap::new(),)* #extra: #other,))
}

/// Returns whether the struct `s` of `def` refuses an undeclared property (`#[serde(deny_unknown_fields)]`).
pub(crate) const fn denies_unknown(def: &TypeDef, s: &Struct) -> bool {
    s.closed && s.additional.is_none() && s.patterns.is_empty() && !def.lenient
}

/// Adds the struct of the object type `id` with `attrs`, and the items that go with it.
fn structure(
    items: &mut Vec<TokenStream>,
    doc: &TokenStream,
    space: &Space<'_>,
    id: TypeId,
    s: &Struct,
    attrs: &TokenStream,
) {
    let def = space.types.get(id);
    let name = type_ident(&def.name);
    // `..Default::default()` keeps struct literals compiling when a later
    // description adds an optional field.
    // Spec defaults: a `default_<field>` per field for serde and a `Default`
    // impl that uses them instead of the own default of each type.
    let defaults: Vec<(&Field, TokenStream)> =
        s.fields.iter().filter_map(|f| field_default(space, f).map(|e| (f, e))).collect();
    let can_default = struct_default(space, s);
    let derive = derives(space, id, can_default && defaults.is_empty());
    let fields = s.fields.iter().map(|f| field(space, f, &type_name(&def.name)));
    let extra = ident(&super::syntax::extra_field(s));
    let (held, readers) = pattern_fields(space, s, &name, &extra);
    let additional = s.additional.as_ref().filter(|_| s.patterns.is_empty()).map(|t| {
        let read = holds_text(space, t).map(|h| {
            let read =
                lit(&format!("::honig::__private::formats::read::<_, _, ::honig::__private::formats::Values<{h}>>"));
            quote!(, deserialize_with = #read)
        });
        let t = ty(space, t, false);
        quote! {
            #[serde(flatten #read)]
            pub #extra: std::collections::BTreeMap<String, #t>,
        }
    });
    // `additionalProperties: false`: an undeclared property is a decode error,
    // so a server answers 400 and a client reports a server off its contract.
    // A lenient client's response type accepts a property that the server added. Its request copy refuses it.
    let closed = denies_unknown(def, s).then(|| quote!(#[serde(deny_unknown_fields)]));
    // `::honig::object!` writes the struct with `remote = "Self"` and the trait impls that decode through `NoSeq`: a
    // derived struct would also decode a JSON array field by field, and `type: object` allows none. An extra map
    // encodes through `UniqueKeys`: an entry named like a declared field would write the name twice.
    let encode = (s.additional.is_some() || !s.patterns.is_empty()).then(|| quote!(#[unique_keys]));
    let sides = space.sides(id).traits();
    items.push(quote! {
        ::honig::object! {
            #[impls(#(#sides),*)]
            #encode
            #doc
            #derive
            #attrs
            #closed
            pub struct #name {
                #(#fields)*
                #additional
                #held
            }
        }
        #readers
    });
    if new_is_safe(space, s) {
        items.push(struct_new(space, &name, s, &extra));
    }
    if !defaults.is_empty() {
        let funs = defaults.iter().map(|(f, e)| {
            let (fun, t) = (format_ident!("default_{}", snake(&f.name)), ty(space, &f.ty, false));
            let constness = const_default(space, f).then(|| quote!(const));
            // Serde's `default = "..."` needs a path; users get defaults through `Default`.
            quote!(#[doc(hidden)] #[must_use] pub #constness fn #fun() -> #t { #e })
        });
        items.push(quote!(impl #name { #(#funs)* }));
        if can_default {
            items.push(default_impl(space, &name, s, &extra));
        }
    }
}

/// Can `new` accept the required fields of `s` by position? Only when it cannot fail and no two of them can swap: no
/// argument is of a checked type, and no two have one type, aliases followed ([`Space::distinct`]). Otherwise the
/// builder is the one constructor.
fn new_is_safe(space: &Space<'_>, s: &Struct) -> bool {
    let args: Vec<&Field> = s.fields.iter().filter(|f| is_arg(space, f)).collect();
    space.distinct(&args.iter().map(|f| &f.ty).collect::<Vec<_>>()) && !args.iter().any(|f| holds_checked(space, &f.ty))
}

/// Returns `new(required...)`: every required field without a spec default in document order. The rest start empty or
/// at their spec default. So a struct literal `..Name::new(...)` cannot leave out a required field as
/// `..Default::default()` can.
fn struct_new(space: &Space<'_>, name: &proc_macro2::Ident, s: &Struct, extra: &proc_macro2::Ident) -> TokenStream {
    let arg = |f: &Field| is_arg(space, f);
    let args = s.fields.iter().filter(|f| arg(f)).map(|f| {
        let (n, t) = (snake_ident(&f.name), field_ty(space, f));
        if super::syntax::converts(space, &f.ty) { quote!(#n: impl Into<#t>) } else { quote!(#n: #t) }
    });
    let inits = s.fields.iter().map(|f| {
        let n = snake_ident(&f.name);
        if arg(f) && super::syntax::converts(space, &f.ty) {
            quote!(#n: #n.into(),)
        } else if arg(f) {
            quote!(#n,)
        } else if is_unit(space, f) {
            let value = unit_value(space, f, &field_ty(space, f));
            quote!(#n: #value,)
        } else if field_default(space, f).is_some() {
            let fun = format_ident!("default_{}", snake(&f.name));
            quote!(#n: Self::#fun(),)
        } else if space.types.nullable(&f.ty).is_some() {
            quote!(#n: ::honig::Nullable::Absent,)
        } else {
            quote!(#n: None,)
        }
    });
    let extra_init = extra_inits(s, extra);
    let count = s.fields.iter().filter(|f| arg(f)).count();
    let many = super::syntax::many_arguments(count, "one argument per required property");
    // `Into::into` is no `const fn`.
    let converts = s.fields.iter().any(|f| arg(f) && super::syntax::converts(space, &f.ty));
    let constness = (!converts
        && s.fields.iter().all(|f| field_default(space, f).is_none() || const_default(space, f)))
    .then(|| quote!(const));
    quote! {
        impl #name {
            #[must_use]
            pub #constness fn new(#(#args),*) -> Self {
                #many
                Self { #(#inits)* #extra_init }
            }
        }
    }
}

/// Returns the `builders` module. Builders sit in a module of their own: `builders::User` cannot clash with a schema
/// named `UserBuilder`. A builder gets the name of its type: the types are named through `types::`.
fn builders_mod(builders: &[TokenStream], names_types: bool) -> Option<TokenStream> {
    let types_import = super::syntax::nested_types_import(names_types);
    (!builders.is_empty()).then(|| {
        quote! {
            pub mod builders {
                #types_import
                #(#builders)*
            }
        }
    })
}

/// Returns the checks of the checked type `n` of `base`, which an earlier type `first` with the same base and keywords
/// runs. With `json` the checks also see the value as JSON.
fn checked_twin(n: &proc_macro2::Ident, first: &proc_macro2::Ident, base: &TokenStream, json: bool) -> TokenStream {
    if json {
        return quote! {
            impl #n {
                fn checked(value: #base, json: &::honig::__private::Content<'_>) -> Result<Self, ::honig::BuildError> {
                    #first::checked(value, json).map(|v| Self(v.0))
                }
            }
            ::honig::checked_json!(#n, #base);
        };
    }
    quote! {
        impl TryFrom<#base> for #n {
            type Error = ::honig::BuildError;
            fn try_from(value: #base) -> Result<Self, ::honig::BuildError> {
                #first::try_from(value).map(|v| Self(v.0))
            }
        }
    }
}

/// Does `t` contain a value that only parsing makes: a checked type, the text of a format without its
/// library, a mail address or host name, or one of them in a list, map, option or box? Each such field needs a `?`,
/// which a builder gathers into one. Other fields build with `new` and struct update.
fn holds_checked(space: &Space<'_>, t: &Ty) -> bool {
    match t {
        Ty::Named(id) => match &space.types.get(*id).kind {
            Kind::Checked(_) => true,
            Kind::Alias(x) => holds_checked(space, x),
            Kind::Struct(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Union(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Pending => false,
        },
        Ty::Leaf(Leaf::Format(f)) => {
            super::syntax::untyped(space.libs, *f)
                || (!space.libs.named.contains_key(f)
                    && matches!(f, Format::Email | Format::IdnEmail | Format::Hostname | Format::IdnHostname))
        }
        Ty::Leaf(_) => false,
        Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Option(_) | Ty::Indirect(_) => {
            t.children().iter().any(|c| holds_checked(space, c))
        }
    }
}

/// Does a field of `s` that its builder accepts refer to a generated type? Then the builder refers to it through
/// `types::`. A required `const` it fills itself.
fn names_types(_space: &Space<'_>, s: &Struct) -> bool {
    s.fields.iter().any(|f| super::syntax::mentions(&f.ty).0)
}

/// Returns the builder of a checked type whose base is a struct, and whether it refers to a generated type. A struct
/// whose schema checks the whole value builds through its fields.
fn checked_builder(space: &Space<'_>, name: &proc_macro2::Ident, c: &Checked) -> Option<(TokenStream, bool)> {
    let Ty::Named(shape) = &c.base else { return None };
    let Kind::Struct(s) = &space.types.get(*shape).kind else { return None };
    let fields = type_ident(&space.types.get(*shape).name);
    let names_types = names_types(space, s);
    Some((builder(space, name, &fields, s), names_types))
}

/// Does a setter of type `t` parse its value? A checked type, a format or a decimal parses text, so its builder keeps
/// the first value that does not parse. A setter of any other type converts with `Into` and cannot fail.
pub(crate) fn parses(space: &Space<'_>, t: &Ty) -> bool {
    match space.types.unalias(t) {
        Ty::Option(x) | Ty::Indirect(x) => parses(space, x),
        Ty::Named(id) => matches!(space.types.get(*id).kind, Kind::Checked(_)),
        Ty::Leaf(Leaf::Format(_) | Leaf::Decimal | Leaf::Decimal128) => true,
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Map(_) | Ty::Tuple(_) => false,
    }
}

/// Returns the builder of `name` for the `builders` module: a typestate builder over the fields of `shape`.
/// It accepts each property by name; `build` exists once every required one is set. `shape` is the struct that contains
/// the fields: `name` itself, or the fields of a checked type whose `try_from` then checks the whole value. A builder
/// whose setters cannot fail and whose value has no rule across its fields is `plain`: `build` returns the value.
fn builder(space: &Space<'_>, name: &proc_macro2::Ident, shape: &proc_macro2::Ident, s: &Struct) -> TokenStream {
    let required = s
        .fields
        .iter()
        .filter(|f| is_arg(space, f))
        .map(|f| Member::new(&f.name, field_ty_in(space, f, true), &f.wire).required_option(f.ty.is_option()));
    let optional = s.fields.iter().filter(|f| !is_arg(space, f) && !is_unit(space, f)).map(|f| {
        let member = |t| Member::new(&f.name, t, &f.wire).deprecated(f.deprecated).unit(is_unit_ty(space, &f.ty));
        if field_default(space, f).is_some() {
            let fun = format_ident!("default_{}", snake(&f.name));
            match space.types.nullable(&f.ty) {
                Some(inner) => member(ty(space, &f.ty, true))
                    .optional_option(ty(space, inner, true), quote!(super::#shape::#fun())),
                None => member(ty(space, &f.ty, true)).optional(Start::Call(quote!(super::#shape::#fun))),
            }
        } else if f.required {
            member(ty(space, &f.ty, true)).optional(Start::Default)
        } else if let Some(inner) = space.types.nullable(&f.ty) {
            member(ty(space, inner, true)).nullable()
        } else {
            member(ty(space, f.ty.non_null(), true)).option()
        }
    });
    let units = s.fields.iter().filter(|f| !is_arg(space, f) && is_unit(space, f)).map(|f| {
        let (n, value) = (snake_ident(&f.name), unit_value(space, f, &field_ty_in(space, f, true)));
        quote!(#n: #value,)
    });
    let extra = ident(&super::syntax::extra_field(s));
    let extras = extra_inits(s, &extra);
    let fixed = quote!(#(#units)* #extras);
    let outer = (name != shape).then(|| quote!(super::#name));
    let plain = outer.is_none() && !s.fields.iter().any(|f| parses(space, &f.ty));
    let members = required.chain(optional).collect();
    Builder { name: name.clone(), target: quote!(super::#shape), outer, plain, members, fixed }.tokens()
}

/// Emits a newtype carried as JSON text inside a string.
fn json_string(items: &mut Vec<TokenStream>, doc: &TokenStream, space: &Space<'_>, def: &TypeDef, t: &Ty) {
    let name = type_ident(&def.name);
    let eq = (!has_float(space, t)).then(|| quote!(Eq,));
    let t = ty(space, t, false);
    let data = enums::data();
    items.push(quote! {
        #doc
        #[derive(#(#data,)* #eq)]
        pub struct #name(pub #t);
        ::honig::json_text_impls!(#name);
    });
}

/// Emits a closed integer enum with one variant per listed value. Any other value fails to parse or decode.
fn int_enum(items: &mut Vec<TokenStream>, doc: &TokenStream, def: &TypeDef, values: &[(Name, i64)]) {
    let n = type_ident(&def.name);
    let names: Vec<_> = values.iter().map(|(v, _)| pascal_ident(v)).collect();
    let nums: Vec<_> = values.iter().map(|(_, x)| proc_macro2::Literal::i64_unsuffixed(*x)).collect();
    let allowed = lit(&one_of(values.iter().map(|(_, v)| v.to_string())));
    // A lenient client's response accepts a value that the server added as `Other`. Its request copy is closed.
    let (unknown, unknown_value, other) = if def.lenient {
        (quote!(Other(i64),), quote!(Self::Other(v) => v,), quote!(other => Ok(Self::Other(other)),))
    } else {
        (
            TokenStream::new(),
            TokenStream::new(),
            quote!(_ => Err(::honig::BuildError::value(::honig::Keyword::Enum, #allowed.to_owned())),),
        )
    };
    let plain = enums::plain();
    items.push(quote! {
        #doc
        #[derive(#(#plain),*)]
        pub enum #n {
            #(#names,)*
            #unknown
        }
        impl #n {
            #[must_use]
            pub const fn value(self) -> i64 {
                match self {
                    #(Self::#names => #nums,)*
                    #unknown_value
                }
            }
        }
        impl TryFrom<i64> for #n {
            type Error = ::honig::BuildError;
            fn try_from(v: i64) -> Result<Self, ::honig::BuildError> {
                match v {
                    #(#nums => Ok(Self::#names),)*
                    #other
                }
            }
        }
        ::honig::int_enum_impls!(#n);
    });
}

/// Emits `pub struct Name(pub T);` that is transparent on the wire.
fn newtype(items: &mut Vec<TokenStream>, doc: &TokenStream, space: &Space<'_>, id: TypeId, def: &TypeDef, t: &Ty) {
    let name = type_ident(&def.name);
    let derive = derives(space, id, false);
    // A library type has its text checked before the library parses it.
    let read = holds_text(space, t).map(|h| {
        let read = lit(&format!("::honig::__private::formats::read::<_, _, {h}>"));
        quote!(#[serde(deserialize_with = #read)])
    });
    let t = ty(space, t, false);
    items.push(quote! {
        #doc
        #derive
        #[serde(transparent)]
        pub struct #name(#read pub #t);
    });
}

/// Returns `new` for a checked integer whose only limits are its bounds: a `const fn` that returns `None` for a value
/// outside them, as `NonZeroU8::new` does. `None` when another keyword also limits the value, or a bound is negative
/// for an unsigned base.
fn literal_constructor(n: &proc_macro2::Ident, base: &TokenStream, ty: &Ty, c: &Constraints) -> Option<TokenStream> {
    use super::checks::{Bound, Within, integer_bound, integer_range};
    let mut rest = c.clone();
    let bounds = [
        (rest.minimum.take(), Bound::AtLeast, quote!(>=)),
        (rest.exclusive_minimum.take(), Bound::Above, quote!(>)),
        (rest.maximum.take(), Bound::AtMost, quote!(<=)),
        (rest.exclusive_maximum.take(), Bound::Below, quote!(<)),
    ];
    if rest != Constraints::default() {
        return None;
    }
    let (mut tests, mut none, mut given_any) = (vec![], false, false);
    for (given, bound, op) in bounds {
        let Some(given) = given else { continue };
        given_any = true;
        // A bound past the range of the type is a literal that does not compile: it is met by every value or by none.
        match integer_bound(&given, bound, ty) {
            Within::Every => {}
            Within::No => none = true,
            Within::Some(b) => tests.push((bound, op, b)),
        }
    }
    let literal = proc_macro2::Literal::i128_unsuffixed;
    let tests: Vec<TokenStream> = match tests.as_slice() {
        // Equal bounds allow one value: `value == b`, not `value >= b && value <= b`.
        [(Bound::AtLeast, _, a), (Bound::AtMost, _, b)] if a == b => {
            let b = literal(*b);
            vec![quote!(value == #b)]
        }
        _ => {
            let (lo, hi) = integer_range(ty);
            tests
                .into_iter()
                .map(|(bound, op, b)| {
                    // At an end of the type a bound leaves one value: clippy denies `value >= i32::MAX`.
                    let one = matches!(bound, Bound::AtLeast) && b == hi || matches!(bound, Bound::AtMost) && b == lo;
                    let op = if one { quote!(==) } else { op };
                    let b = literal(b);
                    quote!(value #op #b)
                })
                .collect()
        }
    };
    let (arg, body) = match (none, tests.is_empty()) {
        (true, _) => (quote!(_), quote!({ None })),
        (false, true) => (quote!(value), quote!({ Some(Self(value)) })),
        (false, false) => (quote!(value), quote!({ if #(#tests)&&* { Some(Self(value)) } else { None } })),
    };
    given_any.then(|| {
        quote! {
            impl #n {
                #[must_use]
                pub const fn new(#arg: #base) -> Option<Self> #body
            }
        }
    })
}

/// Returns `from_static` of the string type `n` checked by its length alone ([`defaults::length_only`]): a constant can
/// hold one.
fn str_literal_constructor(n: &proc_macro2::Ident, c: &Constraints) -> TokenStream {
    // Every length is `0` or more: a `u64` compared with `>= 0` is a warning in the crate of the user.
    let tests: Vec<TokenStream> = match (c.min_length.filter(|&m| m > 0), c.max_length) {
        (Some(min), Some(max)) if min == max => vec![quote!(n == #min)],
        // No length is below `0`: `n <= 0` is a compare that clippy denies.
        (_, Some(0)) => vec![quote!(n == 0)],
        (min, max) => min.map(|m| quote!(n >= #m)).into_iter().chain(max.map(|m| quote!(n <= #m))).collect(),
    };
    let value = quote!(Some(Self(::std::borrow::Cow::Borrowed(value))));
    let body = if tests.is_empty() {
        value
    } else {
        quote! {
            let n = ::honig::__private::char_count(value) as u64;
            if #(#tests)&&* { #value } else { None }
        }
    };
    quote! {
        impl #n {
            #[must_use]
            pub const fn from_static(value: &'static str) -> Option<Self> {
                #body
            }
        }
    }
}

/// Emits a checked newtype: a scalar that only `TryFrom` and decoding build. Both check the keywords of its schema and
/// return the first that the value breaks. The impls shared by every checked type of one base are a macro (see
/// `checked_macros`).
fn checked_type(
    items: &mut Vec<TokenStream>,
    doc: &TokenStream,
    space: &Space<'_>,
    id: TypeId,
    def: &TypeDef,
    c: &Checked,
) {
    let n = type_ident(&def.name);
    let path = quote!(&::honig::__private::InstanceLocation::Root);
    let base = ty(space, &c.base, false);
    let kind = Base::of(c);
    // A scalar's own checks leave out `not`: it is checked here. `checks::checks` checks it for any other base.
    // Whether the checks use `json`, the whole value as a buffer that the checked type binds.
    let json = Cell::new(false);
    let subschemas = (!matches!(kind, Base::Other))
        .then(|| super::checks::subschema_checks(space, &c.constraints, &quote!(&value), &path, Some(&json)));
    let (checks, derive, consts) = match kind {
        Base::Str => {
            let pat = c.constraints.pattern.as_deref().map(|p| {
                let p = lit(p);
                quote!(impl #n { pub const PATTERN: &'static str = #p; })
            });
            let checks = super::checks::string_checks(&c.constraints, &quote!(value.as_str()), &path, Some(&n));
            (checks, quote!(PartialEq, Eq, Hash, PartialOrd, Ord,), pat)
        }
        Base::Float => {
            let checks = super::checks::float_checks(&c.constraints, &quote!(&value), &path);
            (checks, quote!(Copy, PartialEq, PartialOrd,), None)
        }
        Base::Decimal => {
            let limits = c.constraints.decimal128 && c.base == Ty::Leaf(Leaf::Decimal);
            let checks = super::checks::decimal_checks(&c.constraints, &quote!(&value), &path, limits);
            (checks, quote!(PartialEq, Eq, Hash,), None)
        }
        Base::Int => {
            let checks = super::checks::integer_checks(&c.base, &c.constraints, &quote!(&value), &path);
            (checks, quote!(Copy, PartialEq, Eq, Hash, PartialOrd, Ord,), None)
        }
        Base::Other => {
            let checks = super::checks::checks(space, &c.base, &c.constraints, &quote!(&value), &path, Some(&json));
            // A member that the server added meets no keyword of the description: a lenient client accepts it as it is.
            let added = matches!(&c.base, Ty::Named(inner) if {
                let inner = space.types.get(*inner);
                matches!(&inner.kind, Kind::Union(union) if reads_added(inner, union))
            });
            let checks = if added { quote!(if !matches!(value, #base::Other(_)) { #checks }) } else { checks };
            let eq = (!has_float(space, &Ty::Named(id))).then(|| quote!(Eq,));
            // The base decodes the text of its library formats checked, as a field of it would. Otherwise JSON text is
            // parsed once when the checks use it as JSON.
            let de = match holds(space, &c.base) {
                Some(h) => quote!(::honig::checked_deserialize!(#n, #base, read #h);),
                None if json.get() => {
                    quote!(::honig::checked_deserialize!(#n, #base, once);)
                }
                None => quote!(::honig::checked_deserialize!(#n, #base);),
            };
            (checks, quote!(PartialEq, #eq), Some(de))
        }
    };
    let literal_str = defaults::length_only(c).then(|| str_literal_constructor(&n, &c.constraints));
    // A string checked by its length alone holds a `Cow`: `from_static` borrows a literal.
    let inner = if literal_str.is_some() { quote!(::std::borrow::Cow<'static, str>) } else { base.clone() };
    let shared = match kind {
        Base::Str => quote!(#literal_str ::honig::checked_str_impls!(#n);),
        Base::Decimal => quote!(::honig::checked_decimal_impls!(#n, #base);),
        Base::Int | Base::Float => {
            let literal =
                (kind == Base::Int).then(|| literal_constructor(&n, &base, &c.base, &c.constraints)).flatten();
            let count = converts_into_usize(kind, c).then(|| quote!(, usize));
            quote!(#literal ::honig::checked_num_impls!(#n, #base #count);)
        }
        Base::Other => other_impls(space, c, &n, &base),
    };
    let first = space.checked_first(id).map(|first| type_ident(&space.types.get(first).name));
    let text = text_checks(space, c, &path);
    // A text of a format checks its length and pattern before decoding parses the format. Otherwise an earlier
    // checked type of the same base and keywords checks for this one.
    let build = match (&text, first) {
        (Some(text), first) => checked_text(&n, &base, first, text),
        (None, Some(first)) => checked_twin(&n, &first, &base, json.get()),
        (None, None) => checked_try_from(&n, &base, subschemas.as_ref(), &checks, literal_str.is_some(), json.get()),
    };
    // `checked_text!` decodes it too.
    let consts = if text.is_some() { None } else { consts };
    items.push(quote! {
        #doc
        #[derive(Debug, Clone, #derive serde::Serialize)]
        #[serde(transparent)]
        pub struct #n(pub(super) #inner);
        #consts
        #build
        #shared
    });
}

/// Returns the impls of the checked type `n` over `base`, neither text nor a number, and `From` of each branch of `c`
/// that converts into it without its check ([`unchecked_branches`]).
fn other_impls(space: &Space<'_>, c: &Checked, n: &proc_macro2::Ident, base: &TokenStream) -> TokenStream {
    let conversions = unchecked_branches(space, c).into_iter().map(|(variant, branch)| {
        quote! {
            impl From<#branch> for #n {
                fn from(branch: #branch) -> Self {
                    Self(#base::#variant(branch))
                }
            }
        }
    });
    quote!(::honig::checked_impls!(#n, #base); #(#conversions)*)
}

/// Returns the variant and type of each branch of the checked union `c` that converts into it without its check. That
/// holds when the union's only keyword is the `oneOf` of its branches, beside `type: object`, and every other branch
/// requires a property that the branch's struct has no field for and no map of other properties to carry: its value
/// then matches its own branch alone.
fn unchecked_branches(space: &Space<'_>, c: &Checked) -> Vec<(proc_macro2::Ident, TokenStream)> {
    let types = space.types;
    let Ty::Named(inner) = &c.base else { return vec![] };
    let Kind::Union(union) = &types.get(*inner).kind else { return vec![] };
    let rest = Constraints { one_of: vec![], also: vec![], ..c.constraints.clone() };
    let object = |i: &usize| {
        types
            .subschemas
            .get(*i)
            .is_some_and(|(t, k)| *t == Ty::Map(Box::new(Ty::Leaf(Leaf::Any))) && *k == Constraints::default())
    };
    if rest != Constraints::default() || !c.constraints.also.iter().all(object) {
        return vec![];
    }
    let structs: Option<Vec<(TypeId, &Struct)>> = c
        .constraints
        .one_of
        .iter()
        .map(|b| {
            let Branch::Schema(i) = b else { return None };
            let Some((Ty::Named(id), k)) = types.subschemas.get(*i) else { return None };
            let Kind::Struct(s) = &types.get(*id).kind else { return None };
            (*k == Constraints::default()).then_some((*id, s))
        })
        .collect();
    let Some(structs) = structs else { return vec![] };
    let excludes = |own: &Struct, other: &Struct| {
        own.additional.is_none()
            && own.patterns.is_empty()
            && other
                .fields
                .iter()
                .any(|f| f.presence == Presence::Required && !own.fields.iter().any(|o| o.wire == f.wire))
    };
    union
        .variants
        .iter()
        .filter_map(|v| {
            let Ty::Named(id) = &v.ty else { return None };
            let (_, own) = structs.iter().find(|(s, _)| s == id)?;
            structs
                .iter()
                .filter(|(s, _)| s != id)
                .all(|(_, other)| excludes(own, other))
                .then(|| (pascal_ident(&v.name), ty(space, &v.ty, false)))
        })
        .collect()
}

/// Returns `TryFrom` and `Deserialize` of the checked text `n` through `checked_text!`: `first` checks for it, or else
/// its own `check_text` runs `checks`.
fn checked_text(
    n: &proc_macro2::Ident,
    base: &TokenStream,
    first: Option<proc_macro2::Ident>,
    checks: &TokenStream,
) -> TokenStream {
    let own = first.is_none().then(|| {
        quote! {
            impl #n {
                fn check_text(text: &str) -> Result<(), ::honig::BuildError> {
                    ::honig::__private::collect_violations(|out| { #checks })
                }
            }
        }
    });
    let checker = first.unwrap_or_else(|| n.clone());
    quote!(#own ::honig::checked_text!(#n, #base, #checker);)
}

/// Returns the length and pattern checks of `text` when `c` is the `Formatted` text of a format that has them and no
/// other keyword.
fn text_checks(space: &Space<'_>, c: &Checked, path: &TokenStream) -> Option<TokenStream> {
    let k = &c.constraints;
    let formatted = matches!(c.base, Ty::Leaf(Leaf::Format(f)) if super::syntax::formatted(space.libs, f));
    let only_text = !k.never && k.json_checks().is_empty();
    let has_text = k.min_length.is_some() || k.max_length.is_some() || k.pattern.is_some();
    (formatted && only_text && has_text).then(|| super::checks::string_checks(k, &quote!(text), path, None))
}

/// Returns `TryFrom<base>` of the checked type `n`: it runs `subschemas` and `checks` on the value. Checks that look
/// into the value as JSON use one buffer of it, written out once.
fn checked_try_from(
    n: &proc_macro2::Ident,
    base: &TokenStream,
    subschemas: Option<&TokenStream>,
    checks: &TokenStream,
    into: bool,
    reads_json: bool,
) -> TokenStream {
    // `into`: the type holds the value as another type than `base` (a `Cow` of a `String`).
    let value = if into { quote!(value.into()) } else { quote!(value) };
    // A bound that every value of the type meets leaves no check.
    let body = if quote!(#subschemas #checks).is_empty() {
        quote!(Ok(Self(#value)))
    } else {
        quote!(::honig::__private::collect_violations(|out| { #subschemas #checks }).map(|()| Self(#value)))
    };
    if !reads_json {
        return quote! {
            impl TryFrom<#base> for #n {
                type Error = ::honig::BuildError;
                fn try_from(value: #base) -> Result<Self, ::honig::BuildError> {
                    #body
                }
            }
        };
    }
    // The checks see the value as JSON: from the text that it was decoded from, or from the value written out once.
    quote! {
        impl #n {
            fn checked(value: #base, json: &::honig::__private::Content<'_>) -> Result<Self, ::honig::BuildError> {
                #body
            }
        }
        ::honig::checked_json!(#n, #base);
    }
}

/// Returns a `const`. It is a unit struct that encodes to the value and decodes only it.
fn constant(items: &mut Vec<TokenStream>, doc: &TokenStream, def: &TypeDef, value: &serde_json::Value) {
    let n = type_ident(&def.name);
    let (ty, v) = match value {
        serde_json::Value::String(x) => {
            let x = lit(x);
            (quote!(&'static str), quote!(#x))
        }
        serde_json::Value::Bool(b) => (quote!(bool), quote!(#b)),
        serde_json::Value::Number(x) if x.is_u64() => {
            let l = proc_macro2::Literal::u64_suffixed(x.as_u64().unwrap_or_default());
            (quote!(u64), quote!(#l))
        }
        serde_json::Value::Number(x) if x.is_i64() => {
            let l = proc_macro2::Literal::i64_suffixed(x.as_i64().unwrap_or_default());
            (quote!(i64), quote!(#l))
        }
        serde_json::Value::Number(x) => {
            let l = proc_macro2::Literal::f64_suffixed(x.as_f64().unwrap_or_default());
            (quote!(f64), quote!(#l))
        }
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => return structured_constant(items, def, value),
        serde_json::Value::Null => return,
    };
    let plain = enums::plain();
    items.push(quote! {
        #doc
        #[derive(#(#plain,)* Default)]
        pub struct #n;
        impl #n {
            pub const VALUE: #ty = #v;
        }
        ::honig::const_impls!(#n, VALUE);
    });
}

/// Returns a `const` of an object or a list: a unit struct that encodes to the value and decodes only it, as JSON
/// Schema compares values.
fn structured_constant(items: &mut Vec<TokenStream>, def: &TypeDef, value: &serde_json::Value) {
    let n = type_ident(&def.name);
    let doc = doc_opt(def.doc.as_deref());
    let json = super::syntax::json_tokens(value);
    let plain = enums::plain();
    items.push(quote! {
        #doc
        #[derive(#(#plain,)* Default)]
        pub struct #n;
        impl #n {
            #[must_use]
            pub fn value() -> &'static serde_json::Value {
                static VALUE: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
                VALUE.get_or_init(|| #json)
            }
        }
        ::honig::const_impls!(#n);
    });
}
