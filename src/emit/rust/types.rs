//! `types.rs`: one Rust item per `TypeDef` built as a syntax tree.

use std::collections::BTreeMap;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::syntax::{doc_opt, has_float, ident, lit, ty};
use super::{Entry, ItemKind, Part};

use crate::emit::rust::names::{pascal, pascal_with, snake, type_name};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{pascal_ident, snake_ident, type_ident};
use crate::ir::names::Name;
use crate::ir::types::{Constraints, Field, Kind, Leaf, NodeType, Struct, Ty, TypeDef, TypeId, UnionMode};

pub(crate) mod access;
mod aliases;
mod builders;
mod checked;
pub(crate) mod defaults;
mod derives;
mod enums;
mod fields;
mod from_request;
use super::builder::modules;
pub(super) use aliases::{aliases, shared_names};
pub(crate) use builders::parses;
use builders::{builder, checked_builder, new_is_safe, struct_new};
use checked::checked_type;
pub(super) use defaults::default_expr;
use defaults::{const_default, field_default, is_unit, struct_default, unit_value};
use derives::{derives, extra_derives};
use enums::{has_other, one_of, reads_added, str_enum, union};
use fields::{extra_inits, field, field_ty, holds_text, pattern_fields};

/// Returns `types.rs`. A type spelt out twice is declared once and the others are `pub type` aliases of it
/// ([`aliases()`]).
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
                if space.builds(id) {
                    builders.extend(checked_builder(space, &name, c));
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
    let builders = modules(&builders, crate::emit::rust::syntax::nested_types_import);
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

/// The entry of the items of `def`. None for your own type or a constant alias, which `use` brings in. Another alias is
/// a `pub type` of the type that it aliases.
fn entry(def: &TypeDef, name: &proc_macro2::Ident, alias: bool) -> Option<Entry> {
    let kind = match (&def.rust_type, alias) {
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

/// Returns each union variant to box, as the index of the union and of the variant: the largest, while it is far
/// larger than the next (`clippy::large_enum_variant`). A boxed variant is one pointer wide.
pub(super) fn boxed_variants(space: &Space<'_>) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for (i, def) in space.types.defs.iter().enumerate() {
        let Kind::Union(u) = &def.kind else { continue };
        let mut sizes: Vec<(usize, Option<usize>)> = u
            .variants
            .iter()
            .map(|v| {
                let size = space.approx_size(&v.ty);
                (size, (!matches!(v.ty, Ty::Indirect(_))).then_some(size))
            })
            .collect();
        // `Other` is a variant of the enum only: the union does not list it. An `Every` union is a struct.
        if u.mode != UnionMode::Every && (has_other(u) || reads_added(def, u)) {
            sizes.push((space.approx_size(&Ty::Leaf(Leaf::Any)), None));
        }
        out.extend(super::syntax::box_plan(&sizes).into_iter().enumerate().filter(|(_, b)| *b).map(|(v, _)| (i, v)));
    }
    out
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
        // An omitted attribute of a property that may be `null` decodes as `null`.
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
            let default_fn = format_ident!("default_{}", snake(&f.name));
            quote!(#n: Self::#default_fn(),)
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
        let default_fns = defaults.iter().map(|(f, e)| {
            let (default_fn, t) = (format_ident!("default_{}", snake(&f.name)), ty(space, &f.ty, false));
            let constness = const_default(space, f).then(|| quote!(const));
            // Serde's `default = "..."` needs a path; users get defaults through `Default`.
            quote!(#[doc(hidden)] #[must_use] pub #constness fn #default_fn() -> #t { #e })
        });
        items.push(quote!(impl #name { #(#default_fns)* }));
        if can_default {
            items.push(default_impl(space, &name, s, &extra));
        }
    }
}

/// Emits a newtype for `contentMediaType: application/json` on a string, with `runtime::json_text_impls`.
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
