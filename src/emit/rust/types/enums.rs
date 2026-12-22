//! Enums and unions: the types that contain one of several values.

use proc_macro2::TokenStream;
use quote::quote;

use super::super::syntax::{doc_opt, has_float, holds, ident, lit, ty};

use super::defaults::field_default;
use crate::emit::rust::names::pascal;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{pascal_ident, snake_ident, type_ident};
use crate::ir::types::{EnumValue, Field, JsonKind, Kind, Leaf, Ty, TypeDef, Union, UnionMode};

/// Adds the enum of the string values of `def`: one variant per value, and a variant for any other value when
/// `def` is lenient.
pub(super) fn str_enum(items: &mut Vec<TokenStream>, doc: &TokenStream, def: &TypeDef, values: &[EnumValue]) {
    if def.lenient {
        return open_str_enum(items, doc, def, values);
    }
    let n = type_ident(&def.name);
    let variants = values.iter().map(|v| {
        let d = doc_opt(v.doc.as_deref());

        let name = pascal_ident(&v.name);
        quote!(#d #name,)
    });
    // By value: the impls do not depend on the order of the variants, and a reorder of the description changes nothing.
    let mut by_wire: Vec<_> = values.iter().collect();
    by_wire.sort_by(|a, b| a.wire.cmp(&b.wire));
    let names: Vec<_> = by_wire.iter().map(|v| pascal_ident(&v.name)).collect();
    let wires: Vec<_> = by_wire.iter().map(|v| lit(&v.wire)).collect();
    let plain = plain();
    items.push(quote! {
        #doc
        #[derive(#(#plain),*)]
        pub enum #n {
            #(#variants)*
        }
        ::honig::str_enum_impls!(#n { #(#names => #wires),* });
    });
}

/// Emits the string enum of a lenient client's response: a value that it does not list is `Other`, so a value that
/// the server added decodes instead of failing the response. Its request copy is closed.
pub(super) fn open_str_enum(items: &mut Vec<TokenStream>, doc: &TokenStream, def: &TypeDef, values: &[EnumValue]) {
    let n = type_ident(&def.name);
    let variants = values.iter().map(|v| {
        let (d, name) = (doc_opt(v.doc.as_deref()), pascal_ident(&v.name));
        quote!(#d #name,)
    });
    let names: Vec<_> = values.iter().map(|v| pascal_ident(&v.name)).collect();
    let wires: Vec<_> = values.iter().map(|v| lit(&v.wire)).collect();
    items.push(quote! {
        #doc
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum #n {
            #(#variants)*
            Other(String),
        }
        impl #n {
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    #(Self::#names => #wires,)*
                    Self::Other(other) => other,
                }
            }
        }
        impl From<&str> for #n {
            fn from(s: &str) -> Self {
                match s {
                    #(#wires => Self::#names,)*
                    other => Self::Other(other.to_owned()),
                }
            }
        }
        impl std::fmt::Display for #n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
        impl AsRef<str> for #n {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
        impl From<#n> for String {
            fn from(value: #n) -> Self {
                if let #n::Other(other) = value { other } else { value.as_str().to_owned() }
            }
        }
        impl serde::Serialize for #n {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }
        impl<'de> serde::Deserialize<'de> for #n {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                ::honig::__private::decode_str(d, |s| Ok::<_, std::convert::Infallible>(Self::from(s)))
            }
        }
    });
}

/// Does the union have an `Other` variant? Only one that the schema leaves open does: a branch accepts any value
/// (`open`), or a kind that no variant covers is valid (`rest`).
pub(super) const fn has_other(u: &Union) -> bool {
    u.open || u.rest
}

/// Does `Other` contain a member that the server added? Only the response type of a lenient client's tagged union does:
/// its tag matches no variant. A union with a default variant decodes an unknown tag as that variant already.
pub(super) const fn reads_added(def: &TypeDef, u: &Union) -> bool {
    def.lenient && matches!(u.mode, UnionMode::Tagged { default: None, .. })
}

/// Returns the value that no variant of the union accepts: `Other` stores it when the union has one. Else decoding
/// fails.
pub(super) fn no_variant(u: &Union) -> TokenStream {
    if has_other(u) {
        quote!(v.into_value().map(Self::Other))
    } else {
        let keyword = union_keyword(u);
        quote!(Err(::honig::__private::fail(#keyword, "matches no variant")))
    }
}

/// Returns the keyword that a value no variant of `u` accepts breaks: `oneOf` or `anyOf`.
fn union_keyword(u: &Union) -> TokenStream {
    if u.exclusive { quote!(::honig::__private::Keyword::OneOf) } else { quote!(::honig::__private::Keyword::AnyOf) }
}

/// `cyclic`: a value of the union can contain another one, so an untagged one keeps its decisions ([`untagged`]).
pub(super) fn union(
    items: &mut Vec<TokenStream>,
    doc: &TokenStream,
    space: &Space<'_>,
    cyclic: bool,
    def: &TypeDef,
    u: &Union,
) {
    let n = type_ident(&def.name);
    let eq = (!u.variants.iter().any(|v| has_float(space, &v.ty))).then(|| quote!(Eq,));
    if u.mode == UnionMode::Every {
        items.push(every(space, doc, &n, eq.as_ref(), u));
        return;
    }
    let variants = u.variants.iter().map(|v| {
        let (name, t) = (pascal_ident(&v.name), ty(space, &v.ty, false));
        quote!(#name(#t),)
    });
    let memo = cyclic && u.mode == UnionMode::Untagged;
    let deserialize = union_deserialize_impl(space, &n, def, u, memo);
    // Only a union that the schema leaves open stores a value that no variant accepts, or a lenient client's member
    // that the server added. A closed one fails to decode it.
    let open = has_other(u) || reads_added(def, u);
    let other = open.then(|| quote!(Other(serde_json::Value),));
    let ser = union_serialize(space, &n, u, open);
    let access = super::access::union_access(space, def, u, open);
    let data = data();
    items.push(quote! {
        #doc
        #[derive(#(#data,)* #eq)]
        pub enum #n {
            #(#variants)*
            #other
        }
        #ser
        #deserialize
        #access
    });
}

/// Returns an `anyOf` whose object branches one value can match together: a struct of one `Option` per branch.
fn every(
    space: &Space<'_>,
    doc: &TokenStream,
    n: &proc_macro2::Ident,
    eq: Option<&TokenStream>,
    u: &Union,
) -> TokenStream {
    let names: Vec<proc_macro2::Ident> = u.variants.iter().map(|v| snake_ident(&v.name)).collect();
    let tys: Vec<TokenStream> = u.variants.iter().map(|v| ty(space, &v.ty, false)).collect();
    let data = data();
    let buffer = buffer(space, u);
    quote! {
        #doc
        #[derive(#(#data,)* #eq)]
        pub struct #n {
            #(pub #names: Option<#tys>,)*
        }
        impl serde::Serialize for #n {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let mut out = serde_json::Map::new();
                #(if let Some(x) = &self.#names {
                    ::honig::__private::merge_branch(&mut out, x).map_err(serde::ser::Error::custom)?;
                })*
                serde::Serialize::serialize(&out, s)
            }
        }
        impl<'de> serde::Deserialize<'de> for #n {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = ::honig::__private::Content::#buffer(d)?;
                let out = Self { #(#names: v.branch::<#tys>(),)* };
                if #(out.#names.is_none())&&* {
                    return Err(::honig::__private::fail(::honig::__private::Keyword::AnyOf, "matches no branch of `anyOf`"));
                }
                Ok(out)
            }
        }
    }
}

/// Returns `impl Deserialize`: the value is buffered ([`buffer`]), and each branch it tries decodes from that buffer.
pub(super) fn union_deserialize_impl(
    space: &Space<'_>,
    n: &proc_macro2::Ident,
    def: &TypeDef,
    u: &Union,
    memo: bool,
) -> TokenStream {
    if matches!(u.mode, UnionMode::ByKind) && !u.open && !has_other(u) && !reads_added(def, u) {
        return direct(space, n, u);
    }
    let de = union_deserialize(space, def, u, memo);
    let buffer = buffer(space, u);
    if memo {
        return remembered(n, u, &de, &buffer);
    }
    if let Some((name, item, fields)) = shared_items(space, def, u) {
        let (name, item) = (lit(name), ty(space, item, false));
        let puts = u.variants.iter().zip(fields).map(|(v, field)| {
            let v = pascal_ident(&v.name);
            quote!(Self::#v(x) => x.#field = items,)
        });
        return quote! {
            impl<'de> serde::Deserialize<'de> for #n {
                fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                    let decide = |v: ::honig::__private::Content<'de>| { #de };
                    ::honig::__private::shared_items(d, #name, decide, |out, items: Vec<#item>| match out { #(#puts)* })
                }
            }
        };
    }
    quote! {
        impl<'de> serde::Deserialize<'de> for #n {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = ::honig::__private::Content::#buffer(d)?;
                #de
            }
        }
    }
}

/// Returns the array that every branch of `u` requires with the same items: its wire name, the type of an item and its
/// field in each branch. It decodes once, whatever branch the other members choose. `None` for a union with an `Other`,
/// which accepts an array that does not decode, and for an array whose items are checked before they decode.
fn shared_items<'t>(space: &Space<'t>, def: &TypeDef, u: &Union) -> Option<(&'t str, &'t Ty, Vec<proc_macro2::Ident>)> {
    if has_other(u) || reads_added(def, u) {
        return None;
    }
    let fields_of = |t: &Ty| {
        let t = if let Ty::Indirect(inner) = t { inner } else { t };
        let Ty::Named(id) = t else { return None };
        let def = space.types.get(*id);
        let Kind::Struct(s) = &def.kind else { return None };
        def.rust_type.is_none().then_some(&s.fields)
    };
    let branches: Vec<_> = u.variants.iter().map(|v| fields_of(&v.ty)).collect::<Option<_>>()?;
    branches.first()?.iter().find_map(|f| {
        let Ty::Vec(item) = &f.ty else { return None };
        let same = |g: &&Field| g.wire == f.wire && g.ty == f.ty && g.required && field_default(space, g).is_none();
        let fields =
            branches.iter().map(|b| b.iter().find(same).map(|g| snake_ident(&g.name))).collect::<Option<_>>()?;
        holds(space, &f.ty).is_none().then_some((f.wire.as_str(), &**item, fields))
    })
}

/// Returns `impl Deserialize` of a closed union whose branches differ by JSON kind, through `runtime::by_kind`.
fn direct(space: &Space<'_>, n: &proc_macro2::Ident, u: &Union) -> TokenStream {
    let (kinds, _) = kind_arms(space, u);
    let methods = kinds.iter().flat_map(|(ks, name, vty)| {
        let vn = ident(name);
        let decode = match holds(space, vty) {
            Some(h) => {
                let t = ty(space, vty, false);
                quote!(serde::Deserialize::deserialize(d).map(|c: ::honig::__private::formats::Validated<#t, #h>| Self::#vn(c.into_inner())))
            }
            None => quote!(serde::Deserialize::deserialize(d).map(Self::#vn)),
        };
        // The methods are named after JSON Schema's `type` keyword; `kind_arms` spreads `Any` over the kinds.
        ks.iter().filter_map(|k| k.keyword()).map(move |k| {
            let method = quote::format_ident!("{k}");
            quote! {
                fn #method<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                    #decode
                }
            }
        })
    });
    let keyword = union_keyword(u);
    quote! {
        impl<'de> ::honig::__private::ByKind<'de> for #n {
            const KEYWORD: ::honig::__private::Keyword = #keyword;
            #(#methods)*
        }
        impl<'de> serde::Deserialize<'de> for #n {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                ::honig::__private::by_kind(d)
            }
        }
    }
}

/// Returns how a value of `u` is buffered: member by member ([`::honig::__private::Content::members`]), one pass with
/// each member or item as written. A union with a branch that can be a `Decimal` or a checked type itself buffers it as
/// written ([`::honig::__private::Content::exact`]).
fn buffer(space: &Space<'_>, u: &Union) -> proc_macro2::Ident {
    let exact = u.variants.iter().any(|v| as_written(space, &v.ty, &mut vec![]));
    quote::format_ident!("{}", if exact { "exact" } else { "members" })
}

/// Whether a value of `t` decodes from its text and not from a buffer: a `Decimal` keeps its digits, a checked type
/// sees the members its base does not declare. Seen through options, boxes, aliases, newtypes and the branches of a
/// union; `seen` are the unions on the way.
fn as_written(space: &Space<'_>, t: &Ty, seen: &mut Vec<crate::ir::types::TypeId>) -> bool {
    match t {
        Ty::Leaf(l) => matches!(l, Leaf::Decimal | Leaf::Decimal128),
        Ty::Option(x) | Ty::Indirect(x) => as_written(space, x, seen),
        Ty::Named(id) if seen.contains(id) => false,
        Ty::Named(id) => match &space.types.get(*id).kind {
            Kind::Alias(x) | Kind::Newtype(x) | Kind::JsonText(x) => as_written(space, x, seen),
            Kind::Checked(_) => true,
            Kind::Union(x) => {
                seen.push(*id);
                x.variants.iter().any(|v| as_written(space, &v.ty, seen))
            }
            Kind::Struct(_) | Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Pending => false,
        },
        Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) => false,
    }
}

/// Returns `impl Deserialize` of an untagged union whose values can contain one another. It decides each value once
/// ([`::honig::__private::Memo`]): a decision made before tries only the branch that won, or fails as it failed.
fn remembered(n: &proc_macro2::Ident, u: &Union, de: &TokenStream, buffer: &proc_macro2::Ident) -> TokenStream {
    let keyword = union_keyword(u);
    let arms = u.variants.iter().enumerate().map(|(i, v)| {
        let (name, i) = (pascal_ident(&v.name), proc_macro2::Literal::usize_unsuffixed(i));
        quote!(Self::#name(_) => #i,)
    });
    let other = has_other(u).then(|| {
        let i = proc_macro2::Literal::usize_unsuffixed(u.variants.len());
        quote!(Self::Other(_) => #i,)
    });
    // Only an open union keeps the value: its `Other` stores it.
    let (value, arg) = if u.open {
        (quote!(::honig::__private::Content<'_>), quote!(v))
    } else {
        (quote!(&::honig::__private::Content<'_>), quote!(&v))
    };
    quote! {
        impl #n {
            fn decide<E: serde::de::Error>(v: #value, won: Option<usize>) -> Result<Self, E> {
                #de
            }

            const fn branch(&self) -> usize {
                match self {
                    #(#arms)*
                    #other
                }
            }
        }
        impl<'de> serde::Deserialize<'de> for #n {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = ::honig::__private::Content::#buffer(d)?;
                let memo = ::honig::__private::Memo::open::<Self>(&v);
                let decided = memo.recorded();
                if let Some(Err(e)) = &decided {
                    return Err(::honig::__private::fail(#keyword, e.clone()));
                }
                let out = Self::decide(#arg, decided.and_then(Result::ok));
                memo.record(out.as_ref().map(Self::branch).map_err(ToString::to_string));
                out
            }
        }
    }
}

/// Does the variant type declare the discriminator itself: a required string property, or one whose `const` is `tag`?
/// Then it encodes directly without a buffer.
pub(super) fn declares_tag(space: &Space<'_>, t: &Ty, property: &str, tag: &str) -> bool {
    let t = if let Ty::Indirect(inner) = t { inner } else { t };
    let Ty::Named(id) = t else { return false };
    let holds = |f: &Ty| {
        *f == Ty::Leaf(Leaf::String)
            || matches!(f, Ty::Named(c) if matches!(&space.types.get(*c).kind, Kind::Const(serde_json::Value::String(v)) if v == tag))
    };
    matches!(&space.types.get(*id).kind, Kind::Struct(s) if s.fields.iter().any(|f| f.wire == property && f.required && holds(&f.ty)))
}

/// Returns `Serialize` of the union `n`: each variant as its value, and a variant
/// whose struct does not carry its tag with the tag put in.
pub(super) fn union_serialize(space: &Space<'_>, n: &proc_macro2::Ident, u: &Union, other: bool) -> TokenStream {
    let arms = u.variants.iter().map(|v| {
        let name = pascal_ident(&v.name);
        match (&u.mode, v.tags.first()) {
            // The struct carries the tag: its value is the caller's to keep right.
            (UnionMode::Tagged { property, .. }, Some(tag)) if !declares_tag(space, &v.ty, property, tag) => {
                quote!(Self::#name(v) => ::honig::__private::serialize_tagged(v, #property, #tag, s),)
            }
            _ => quote!(Self::#name(v) => serde::Serialize::serialize(v, s),),
        }
    });
    let other = other.then(|| quote!(Self::Other(v) => serde::Serialize::serialize(v, s),));
    quote! {
        impl serde::Serialize for #n {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                match self {
                    #(#arms)*
                    #other
                }
            }
        }
    }
}

/// Returns the buffered value `v` decoded into variant `name` of type `t`. A library type has its text checked first.
pub(super) fn conv(space: &Space<'_>, name: &str, t: &Ty) -> TokenStream {
    let name = ident(name);
    match holds(space, t) {
        Some(h) => {
            let t = ty(space, t, false);
            quote!(v.decode_into(|c: ::honig::__private::formats::Validated<#t, #h>| Self::#name(c.into_inner())))
        }
        None => quote!(v.decode_into(Self::#name)),
    }
}

/// Returns the buffered value `v` decoded as `t` without consuming it, `None` when it does not fit. A library type has
/// its text checked first.
pub(super) fn branch(space: &Space<'_>, t: &Ty) -> TokenStream {
    let decoded = decoded(space, t);
    match holds(space, t) {
        Some(_) => quote!(v.branch::<#decoded>().map(::honig::__private::formats::Validated::into_inner)),
        None => quote!(v.branch::<#decoded>()),
    }
}

/// Returns the type that a value of `t` decodes as: `t`, or `Validated` where a library format checks its text.
fn decoded(space: &Space<'_>, t: &Ty) -> TokenStream {
    let rust = ty(space, t, false);
    match holds(space, t) {
        Some(h) => quote!(::honig::__private::formats::Validated<#rust, #h>),
        None => rust,
    }
}

pub(super) fn union_deserialize(space: &Space<'_>, def: &TypeDef, u: &Union, memo: bool) -> TokenStream {
    match &u.mode {
        UnionMode::Tagged { property, default } => {
            let property = lit(property);
            // The default variant needs no tag of its own: its tags and unknown ones share the fallback
            // (clippy `match_same_arms`).
            let tagged: Vec<_> = u
                .variants
                .iter()
                .enumerate()
                .filter(|(i, v)| !v.tags.is_empty() && *default != Some(*i))
                .map(|(_, v)| v)
                .collect();
            let arms = tagged.iter().map(|v| {
                let tags = v.tags.iter().map(|t| lit(t));
                let c = conv(space, &pascal(&v.name), &v.ty);
                quote!(Some(#(#tags)|*) => #c,)
            });
            // The tag borrows `v`: `Other` keeps a copy of it.
            let fallback = match default {
                Some(i) => conv(space, &pascal(&u.variants[*i].name), &u.variants[*i].ty),
                None if has_other(u) => quote!(v.clone().into_value().map(Self::Other)),
                None => no_variant(u),
            };
            // A lenient client decodes a tag that matches no variant as `Other`: the server added the member. A value
            // without a tag still fails.
            let added = reads_added(def, u).then(|| quote!(Some(_) => v.clone().into_value().map(Self::Other),));
            quote! {
                match v.tag(#property).as_deref() {
                    #(#arms)*
                    #added
                    _ => #fallback,
                }
            }
        }
        UnionMode::ByKind => by_kind(space, u),
        // [`union`] writes an `Every` union as a struct and never decodes it here.
        UnionMode::Untagged | UnionMode::Every => untagged(space, u, memo),
    }
}

/// Returns what rules each branch out before it decodes: the JSON kind of the value `value` and the fields of a
/// struct. [`untagged`] names each `fit_<i>` and computes it once.
fn guards(space: &Space<'_>, u: &Union, value: &TokenStream) -> Vec<Option<TokenStream>> {
    (u.variants.iter())
        .map(|v| {
            // serde lets a struct decode an array by position. So a branch of a known kind only sees values of
            // that kind.
            let kind = match space.kind_of(&v.ty) {
                JsonKind::Object => Some(kind_path(JsonKind::Object)),
                JsonKind::Array => Some(kind_path(JsonKind::Array)),
                JsonKind::String => Some(kind_path(JsonKind::String)),
                JsonKind::Bool => Some(kind_path(JsonKind::Bool)),
                JsonKind::Null | JsonKind::Integer | JsonKind::Number | JsonKind::Any => None,
            }
            .map(|k| quote!(v.kind() == #k));
            let inner = if let Ty::Indirect(i) = &v.ty { i.as_ref() } else { &v.ty };
            match (kind, fits(space, inner, value)) {
                (Some(k), Some(f)) => Some(quote!(#k && #f)),
                (k, f) => k.or(f),
            }
        })
        .collect()
}

/// Returns the code that keeps `explain` of variant `i` of `u`, which says why it does not decode: the variant whose
/// constant the value carries is the one to report, else the first.
fn failed(u: &Union, i: usize, explain: &TokenStream) -> TokenStream {
    match u.pins.as_ref().and_then(|(p, c)| Some((p, c[i].as_ref()?))) {
        Some((property, constant)) => quote! {
            if v.tag(#property).as_deref() == Some(#constant) {
                first = Some(#explain);
            } else {
                first.get_or_insert(#explain);
            }
        },
        None => quote!(first.get_or_insert(#explain);),
    }
}

/// Tries each branch in the order of the variant names. `anyOf` has no order, so a reorder of the branches in the
/// description changes no decoded value.
/// `memo`: a decision made before names the one branch to try, `won` ([`remembered`]).
pub(super) fn untagged(space: &Space<'_>, u: &Union, memo: bool) -> TokenStream {
    let keyword = union_keyword(u);
    // A remembered closed union borrows the value ([`remembered`]).
    let value = if memo && !u.open { quote!(v) } else { quote!(&v) };
    let guards = guards(space, u, &value);
    // Each index is as wide as the last: clippy reads `fit_1` beside `fit_10` as one name misspelt.
    let width = u.variants.len().saturating_sub(1).to_string().len();
    let fit = |i: usize| quote::format_ident!("fit_{i:0width$}");
    let lets = guards.iter().enumerate().filter_map(|(i, g)| {
        let (name, g) = (fit(i), g.as_ref()?);
        Some(quote!(let #name = #g;))
    });
    // A closed `oneOf` counts its matches: exactly one must accept the value. An open one has a branch that accepts any
    // value, which its whole schema judges instead.
    let counts = u.exclusive && !u.open;
    let mut order: Vec<(usize, &crate::ir::types::Variant)> = u.variants.iter().enumerate().collect();
    order.sort_by_key(|(_, v)| pascal(&v.name));
    let scores = (!counts).then(|| kept_scores(space, &order, &value)).flatten();
    let tries = order.into_iter().map(|(i, v)| {
        let (name, t) = (pascal_ident(&v.name), ty(space, &v.ty, false));
        // An open union always decodes because its `Other` accepts anything. As a branch it matches only through one
        // of its own variants. So the branches after it still get their turn. A boxed one too.
        let (inner, boxed) = if let Ty::Indirect(i) = &v.ty { (i.as_ref(), true) } else { (&v.ty, false) };
        let union = matches!(inner, Ty::Named(id) if {
            let d = space.types.get(*id);
            matches!(&d.kind, Kind::Union(x) if has_other(x) || reads_added(d, x))
        });
        // `oneOf`: every branch decodes and the matches are counted. The first one is the answer.
        let matched = if counts {
            quote! {{ matches += 1; found.get_or_insert(Self::#name(x)); }}
        } else {
            quote!(return Ok(Self::#name(x)))
        };
        let attempt = if union {
            let it = ty(space, inner, false);
            let x = if boxed { quote!(x.as_ref()) } else { quote!(x) };
            let failed = failed(u, i, &quote!(::honig::__private::explain::<#t>));
            quote! {
                match v.branch::<#t>() {
                    Some(x) if !matches!(#x, #it::Other(_)) => #matched,
                    Some(_) => {}
                    None => { #failed }
                }
            }
        } else {
            let point = decoded(space, &v.ty);
            let failed = failed(u, i, &quote!(::honig::__private::explain::<#point>));
            let decoded = branch(space, &v.ty);
            quote! {
                match #decoded {
                    Some(x) => #matched,
                    None => { #failed }
                }
            }
        };
        // Decoding checks every keyword: the first branch that decodes is the answer. A branch whose shape fits but
        // that does not decode keeps its error, so that a closed union says what is wrong with the closest one.
        let won = memo.then(|| quote!(won.is_none_or(|w| w == #i)));
        let f = guards[i].is_some().then(|| fit(i)).map(|f| quote!(#f));
        let condition = match (won, f) {
            (Some(w), Some(f)) => Some(quote!(#w && #f)),
            (Some(c), None) | (None, Some(c)) => Some(c),
            (None, None) => None,
        };
        (condition, attempt)
    });
    // When none decodes, an open union has a branch that accepts any value: `Other` stores it.
    let end = if u.open {
        quote!(v.into_value().map(Self::Other))
    } else {
        quote!(Err(::honig::__private::no_branch(#keyword, #value, first)))
    };
    let (count, counted) = counting(counts);
    let tries = in_order(tries, scores);
    quote! {
        #(#lets)*
        let mut first: ::honig::__private::FirstFailure = None;
        #count
        #tries
        #counted
        #end
    }
}

/// Returns the attempts, each `(condition, attempt)`, in the order of the names, or by `scores` when there are some:
/// the one that keeps the most members first.
fn in_order(
    tries: impl Iterator<Item = (Option<TokenStream>, TokenStream)>,
    scores: Option<Vec<TokenStream>>,
) -> TokenStream {
    let Some(scores) = scores else {
        let each = tries.map(|(c, attempt)| match c {
            Some(c) => quote!(if #c { #attempt }),
            None => quote!({ #attempt }),
        });
        return quote!(#(#each)*);
    };
    let arms = tries.enumerate().map(|(p, (c, attempt))| {
        let p = proc_macro2::Literal::usize_unsuffixed(p);
        let guard = c.map(|c| quote!(if #c));
        quote!(#p #guard => { #attempt })
    });
    let at = (0..scores.len()).map(proc_macro2::Literal::usize_unsuffixed);
    quote! {
        let mut ranked = [#((#scores, #at)),*];
        ranked.sort_by_key(|(kept, _)| ::std::cmp::Reverse(*kept));
        for (_, branch) in ranked {
            match branch { #(#arms)* _ => {} }
        }
    }
}

/// Returns, per branch in `order`, how many members of the value it keeps (`runtime::kept_members`), when two branches
/// or more are objects. A tie keeps the order of the names.
fn kept_scores(
    space: &Space<'_>,
    order: &[(usize, &crate::ir::types::Variant)],
    value: &TokenStream,
) -> Option<Vec<TokenStream>> {
    let members: Vec<Option<(Vec<String>, bool)>> = order.iter().map(|(_, v)| object_members(space, &v.ty)).collect();
    (members.iter().flatten().count() > 1).then(|| {
        members
            .into_iter()
            .map(|m| match m {
                Some((_, true)) => quote!(::honig::__private::kept_members(#value, ::honig::__private::Members::All)),
                Some((names, false)) => {
                    let names = names.iter().map(|n| lit(n));
                    quote!(::honig::__private::kept_members(#value, ::honig::__private::Members::Declared(&[#(#names),*])))
                }
                None => quote!(0_usize),
            })
            .collect()
    })
}

/// Returns the names that the object type `t` declares, and whether it keeps every other member too (a map of the
/// rest). `None` for a type that is no struct.
fn object_members(space: &Space<'_>, t: &Ty) -> Option<(Vec<String>, bool)> {
    let end = t.follow(|t| match t {
        Ty::Indirect(x) => Some(x),
        Ty::Named(id) => match &space.types.get(*id).kind {
            Kind::Alias(x) => Some(x),
            Kind::Checked(c) => Some(&c.base),
            Kind::Struct(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Union(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Pending => None,
        },
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Option(_) => None,
    });
    let Ok(Ty::Named(id)) = end else { return None };
    let Kind::Struct(s) = &space.types.get(*id).kind else { return None };
    let names = s.fields.iter().map(|f| f.wire.clone()).collect();
    Some((names, s.additional.is_some() || !s.patterns.is_empty()))
}

/// Returns what a `oneOf` that `counts` declares before its branches and decides after them: how many decoded and the
/// first, which is the answer when it is the only one. Empty when it accepts the first branch that decodes.
pub(super) fn counting(counts: bool) -> (TokenStream, TokenStream) {
    if !counts {
        return (TokenStream::new(), TokenStream::new());
    }
    (
        quote!(let mut matches = 0_usize; let mut found: Option<Self> = None;),
        quote! {
            match (matches, found) {
                (1, Some(one)) => return Ok(one),
                (n, Some(_)) => return Err(::honig::__private::fail(::honig::__private::Keyword::OneOf, format!("matches {n} of `oneOf`, not exactly one"))),
                (_, None) => {}
            }
        },
    )
}

/// `::honig::__private::fits_fields(v, ...)` of the value `v` (`&v` or a reference) for a struct branch: the fields that must be
/// present and the kinds that each may have.
/// It never refuses a value that the branch decodes: a kind that a type decodes from more than one JSON kind (a
/// `Decimal`, an untyped value, an open union) is not checked, an integer may come as a number, and an optional or
/// nullable field may be absent or `null`. `None` when there is nothing to check.
pub(super) fn fits(space: &Space<'_>, t: &Ty, v: &TokenStream) -> Option<TokenStream> {
    let Ty::Named(id) = t else { return None };
    let Kind::Struct(s) = &space.types.get(*id).kind else { return None };
    let checks: Vec<TokenStream> = s
        .fields
        .iter()
        .filter_map(|f| {
            let optional = space.types.nullable(&f.ty).is_some();
            let present = f.required && field_default(space, f).is_none() && !optional;
            let mut kinds: Vec<JsonKind> = match space.kind_of(&f.ty) {
                _ if reads_several_kinds(space, &f.ty) => vec![],
                JsonKind::Any => vec![],
                JsonKind::Null => vec![JsonKind::Null],
                JsonKind::Bool => vec![JsonKind::Bool],
                JsonKind::Integer | JsonKind::Number => vec![JsonKind::Integer, JsonKind::Number],
                JsonKind::String => vec![JsonKind::String],
                JsonKind::Array => vec![JsonKind::Array],
                JsonKind::Object => vec![JsonKind::Object],
            };
            if !kinds.is_empty() && (optional || !f.required) {
                kinds.push(JsonKind::Null);
            }
            (present || !kinds.is_empty()).then(|| {
                let (wire, kinds) = (lit(&f.wire), kinds.iter().map(|k| kind_path(*k)));
                let presence = if present { quote!(Required) } else { quote!(Optional) };
                quote!((#wire, ::honig::__private::Presence::#presence, &[#(#kinds),*]))
            })
        })
        .collect();
    (!checks.is_empty()).then(|| quote!(::honig::__private::fits_fields(#v, &[#(#checks),*])))
}

/// Whether `t` decodes from more JSON kinds than [`TypeSpace::kind_of`](crate::ir::types::TypeSpace::kind_of) names: a
/// `Decimal` decodes from a number or a string and bytes decode from an array or a string. Seen through options, boxes,
/// aliases and newtypes.
pub(super) fn reads_several_kinds(space: &Space<'_>, t: &Ty) -> bool {
    let end = t.follow(|t| match t {
        Ty::Option(x) | Ty::Indirect(x) => Some(x),
        Ty::Named(id) => match &space.types.get(*id).kind {
            Kind::Alias(x) | Kind::Newtype(x) | Kind::JsonText(x) => Some(x),
            Kind::Struct(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Checked(_)
            | Kind::Const(_)
            | Kind::Union(_)
            | Kind::Pending => None,
        },
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) => None,
    });
    matches!(end, Ok(Ty::Leaf(Leaf::Decimal | Leaf::Decimal128 | Leaf::Bytes)) | Err(_))
}

/// A variant of a union by kind: the JSON kinds that it takes, its name and its type.
type KindArm<'u> = (Vec<JsonKind>, String, &'u Ty);

/// Returns the variant that each JSON kind decodes as, the first variant of a kind taking it, and the kinds that no
/// variant takes.
fn kind_arms<'u>(space: &Space<'_>, u: &'u Union) -> (Vec<KindArm<'u>>, Vec<JsonKind>) {
    let mut kinds: Vec<(JsonKind, String, &Ty)> =
        u.variants.iter().map(|v| (space.kind_of(&v.ty), pascal(&v.name), &v.ty)).collect();
    kinds.sort_by_key(|(k, ..)| *k);
    let mut covered: Vec<JsonKind> = vec![];
    let mut arms = vec![];
    for (kind, name, vty) in kinds {
        let ks: Vec<JsonKind> = match kind {
            JsonKind::Null => vec![JsonKind::Null],
            JsonKind::Bool => vec![JsonKind::Bool],
            JsonKind::Integer => vec![JsonKind::Integer],
            // A number variant also accepts integers. An integer variant sorts first and takes them.
            JsonKind::Number => vec![JsonKind::Integer, JsonKind::Number],
            JsonKind::String => vec![JsonKind::String],
            JsonKind::Array => vec![JsonKind::Array],
            JsonKind::Object => vec![JsonKind::Object],
            JsonKind::Any => JsonKind::VALUES.to_vec(),
        };
        let fresh: Vec<JsonKind> = ks.into_iter().filter(|k| !covered.contains(k)).collect();
        if !fresh.is_empty() {
            covered.extend(&fresh);
            arms.push((fresh, name, vty));
        }
    }
    let rest = JsonKind::VALUES.iter().copied().filter(|k| !covered.contains(k)).collect();
    (arms, rest)
}

/// Returns `match v.kind()`: every kind is named and there is no wildcard.
pub(super) fn by_kind(space: &Space<'_>, u: &Union) -> TokenStream {
    let (kinds, rest) = kind_arms(space, u);
    let arms = kinds.iter().map(|(ks, name, vty)| {
        let pats = ks.iter().map(|k| kind_path(*k));
        let c = if u.open {
            // An open union has a branch that accepts any value. A value of this kind that does not decode as the
            // variant, which checks its keywords, is that branch's: `Other` stores it.
            let (vn, decoded) = (ident(name), branch(space, vty));
            quote!(#decoded.map_or_else(|| v.into_value().map(Self::Other), |x| Ok(Self::#vn(x))))
        } else {
            conv(space, name, vty)
        };
        quote!(#(#pats)|* => #c,)
    });
    let rest: Vec<TokenStream> = rest.iter().map(|k| kind_path(*k)).collect();
    let none = no_variant(u);
    let other = (!rest.is_empty()).then(|| quote!(#(#rest)|* => #none,));
    quote! {
        match v.kind() {
            #(#arms)*
            #other
        }
    }
}

/// The JSON kinds of `::honig::__private::Kind` as the emitter spells them.
/// Returns the variant of `::honig::__private::Kind` that stands for `k`.
fn kind_name(k: JsonKind) -> proc_macro2::Ident {
    quote::format_ident!("{k:?}")
}

/// Returns `::honig::__private::Kind::<k>`.
fn kind_path(k: JsonKind) -> TokenStream {
    let name = kind_name(k);
    quote!(::honig::__private::Kind::#name)
}

/// Returns the message of a value that a closed enum does not list. It names the values that the enum lists, not the
/// refused one.
pub(super) fn one_of(values: impl Iterator<Item = String>) -> String {
    let allowed = values.map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", ");
    format!("is not one of {allowed}")
}

/// The derives of a fieldless enum or a constant: a value of either carries no data, so it has every comparison.
pub(super) const PLAIN: [&str; 8] = ["Debug", "Clone", "Copy", "PartialEq", "Eq", "Hash", "PartialOrd", "Ord"];

/// The derives of a type that carries data: a struct, a union or a newtype. `Eq` comes on top unless it holds a float.
pub(super) const DATA: [&str; 3] = ["Debug", "Clone", "PartialEq"];

/// The idents of [`PLAIN`], for `#[derive(..)]`.
pub(super) fn plain() -> impl Iterator<Item = proc_macro2::Ident> {
    idents(&PLAIN)
}

/// The idents of [`DATA`], for `#[derive(..)]`.
pub(super) fn data() -> impl Iterator<Item = proc_macro2::Ident> {
    idents(&DATA)
}

fn idents(derives: &'static [&'static str]) -> impl Iterator<Item = proc_macro2::Ident> {
    derives.iter().map(|d| quote::format_ident!("{d}"))
}

#[cfg(test)]
mod tests {

    /// The message of a closed enum quotes each value it lists.
    #[test]
    fn one_of_quotes_each_listed_value() {
        let message = super::one_of(["draft", "paid"].into_iter().map(str::to_owned));
        assert_eq!(message, "is not one of `draft`, `paid`");
    }

    /// Each kind is the last segment of its path.
    #[test]
    fn a_kind_is_named_after_its_path() {
        let names: Vec<String> = super::JsonKind::VALUES.iter().map(|k| super::kind_name(*k).to_string()).collect();
        assert_eq!(names, ["Null", "Bool", "Integer", "Number", "String", "Array", "Object"]);
    }
}
