//! Rust syntax helpers shared by the emitters.

use std::collections::BTreeMap;

use proc_macro2::{Ident, Literal, Span, TokenStream};
use quote::{ToTokens as _, format_ident, quote};

use crate::emit::rust::names::{pascal, pascal_with, snake, type_name};
use crate::emit::rust::space::{Space, WORD};
use crate::ir::names::Name;
use crate::ir::types::{Format, Int, Leaf, Ty, TypeId, Union};
use crate::settings::FormatLibs;

/// Returns a Rust string literal with every special character escaped.
pub(crate) fn lit(s: &str) -> Literal {
    Literal::string(s)
}

/// Returns an identifier. Every name reaching here went through `ir::names`.
pub(crate) fn ident(s: &str) -> Ident {
    Ident::new(s, Span::call_site())
}

/// Returns the type at `p`, a path of identifiers such as `crate::ids::OrderId` or `::time::Date`.
pub(crate) fn path(p: &str) -> TokenStream {
    let lead = p.starts_with("::").then(|| quote!(::));
    let segs = p.trim_start_matches("::").split("::").map(ident);
    quote!(#lead #(#segs)::*)
}

/// Returns a [`Name`] as a `snake_case` identifier for fields, parameters and functions.
pub(crate) fn snake_ident(n: &Name) -> Ident {
    ident(&snake(n))
}

/// Returns the setter of a builder for `n`: its snake name, with `_` when that is the name of a method of the builder or
/// one that clippy reserves for an iterator.
pub(crate) fn builder_setter(n: &Name) -> Ident {
    let mut setter = snake(n);
    if ["build", "iter", "new"].contains(&setter.as_str()) {
        setter.push('_');
    }
    ident(&setter)
}

/// Does `tokens` name the identifier `name`, also inside a group?
pub(crate) fn names_ident(tokens: &TokenStream, name: &str) -> bool {
    tokens.clone().into_iter().any(|t| match t {
        proc_macro2::TokenTree::Ident(i) => i == name,
        proc_macro2::TokenTree::Group(g) => names_ident(&g.stream(), name),
        proc_macro2::TokenTree::Punct(_) | proc_macro2::TokenTree::Literal(_) => false,
    })
}

/// Does a path in `tokens` start at the module `types`, also inside a group? A field named `types` is no path.
pub(crate) fn names_types(tokens: &TokenStream) -> bool {
    let mut tokens = tokens.clone().into_iter().peekable();
    while let Some(token) = tokens.next() {
        let found = match token {
            proc_macro2::TokenTree::Ident(i) => {
                i == "types"
                    && matches!(tokens.peek(), Some(proc_macro2::TokenTree::Punct(p))
                        if p.as_char() == ':' && p.spacing() == proc_macro2::Spacing::Joint)
            }
            proc_macro2::TokenTree::Group(g) => names_types(&g.stream()),
            proc_macro2::TokenTree::Punct(_) | proc_macro2::TokenTree::Literal(_) => false,
        };
        if found {
            return true;
        }
    }
    false
}

/// Returns a [`Name`] as a `PascalCase` identifier: types and variants.
pub(crate) fn pascal_ident(n: &Name) -> Ident {
    ident(&pascal(n))
}

/// Returns the identifier of a type named `n`: [`type_name`].
pub(crate) fn type_ident(n: &Name) -> Ident {
    ident(&type_name(n))
}

/// Returns `///` lines (as `#[doc]` attributes) from rustdoc-safe text.
pub(crate) fn docs(d: &str) -> TokenStream {
    let lines = doc_lines(d);
    quote!(#(#[doc = #lines])*)
}

/// Returns inner `//!` docs from rustdoc-safe text.
pub(crate) fn inner_docs(d: &str) -> TokenStream {
    let lines = doc_lines(d);
    quote!(#(#![doc = #lines])*)
}

/// Returns the text of each doc line of `d`: a space before it, or nothing for a blank line. Controls such as `\r`
/// never reach a doc comment.
fn doc_lines(d: &str) -> impl Iterator<Item = String> {
    d.lines().map(|l| {
        let l: String = l.chars().filter(|c| !c.is_control()).collect();
        if l.trim().is_empty() { String::new() } else { format!(" {l}") }
    })
}

/// Docs from spec prose or none. A doc that restates the name of the item is noise.
pub(crate) fn doc_opt(d: Option<&str>) -> TokenStream {
    d.map(str::trim).filter(|d| !d.is_empty()).map(|d| docs(&super::rustdoc::rustdoc(d))).unwrap_or_default()
}

/// Is `t`, or what it is an `Option` of, `()`?
pub(crate) fn is_unit_ty(space: &Space<'_>, t: &Ty) -> bool {
    matches!(space.types.unalias(t.non_null()), Ty::Leaf(Leaf::Unit))
}

/// Does an argument of type `t` accept `impl Into<..>`? Only where every conversion is lossless and a literal
/// still infers: an integer literal falls back to `i32`, which converts into `i32` and `i64` only.
pub(crate) fn converts(space: &Space<'_>, t: &Ty) -> bool {
    matches!(space.types.unalias(t), Ty::Leaf(Leaf::String | Leaf::Int(Int::I32 | Int::I64) | Leaf::F64 | Leaf::Binary))
}

/// Returns the Rust type of `ty`. Named types get `types::` when `qualify` is set.
pub(crate) fn ty(space: &Space<'_>, t: &Ty, qualify: bool) -> TokenStream {
    let named = |id: TypeId| {
        let n = type_ident(&space.types.get(id).name);
        if qualify { quote!(types::#n) } else { quote!(#n) }
    };
    ty_with(space, t, &named)
}

/// Returns [`ty`] with named types written by `named`.
pub(crate) fn ty_with(space: &Space<'_>, t: &Ty, named: &dyn Fn(TypeId) -> TokenStream) -> TokenStream {
    let inner = |x: &Ty| ty_with(space, x, named);
    match t {
        Ty::Leaf(Leaf::Bool) => quote!(bool),
        Ty::Leaf(Leaf::Int(Int::I8)) => quote!(i8),
        Ty::Leaf(Leaf::Int(Int::I16)) => quote!(i16),
        Ty::Leaf(Leaf::Int(Int::I32)) => quote!(i32),
        Ty::Leaf(Leaf::Int(Int::I64)) => quote!(i64),
        Ty::Leaf(Leaf::Int(Int::U8)) => quote!(u8),
        Ty::Leaf(Leaf::Int(Int::U16)) => quote!(u16),
        Ty::Leaf(Leaf::Int(Int::U32)) => quote!(u32),
        Ty::Leaf(Leaf::Int(Int::U64)) => quote!(u64),
        Ty::Leaf(Leaf::F32) => quote!(f32),
        Ty::Leaf(Leaf::F64) => quote!(f64),
        Ty::Leaf(Leaf::Decimal) => quote!(::honig::Decimal),
        Ty::Leaf(Leaf::Decimal128) => quote!(::honig::Decimal128),
        Ty::Leaf(Leaf::String) => quote!(String),
        Ty::Leaf(Leaf::Bytes) => quote!(Vec<u8>),
        Ty::Leaf(Leaf::Binary) => quote!(::honig::Binary),
        Ty::Leaf(Leaf::Format(f)) => format_ty(space.libs, *f),
        Ty::Leaf(Leaf::Any) => quote!(serde_json::Value),
        Ty::Leaf(Leaf::Unit) => quote!(()),
        Ty::Named(id) => named(*id),
        Ty::Vec(x) => {
            let x = inner(x);
            quote!(Vec<#x>)
        }
        Ty::Array(x, n) => {
            let (x, n) = (inner(x), Literal::usize_unsuffixed(*n));
            quote!([#x; #n])
        }
        Ty::Map(x) => {
            let x = inner(x);
            quote!(std::collections::BTreeMap<String, #x>)
        }
        Ty::Option(x) => {
            let x = inner(x);
            quote!(Option<#x>)
        }
        Ty::Indirect(x) => {
            let x = inner(x);
            quote!(Box<#x>)
        }
        Ty::Tuple(xs) => {
            let xs = xs.iter().map(inner);
            quote!((#(#xs,)*))
        }
    }
}

/// Returns the arms of a `match` on a value of `u`: each variant with its value as `x` and its body of `bodies`.
/// Variants with one Rust type and one body share an arm (clippy `match_same_arms`).
pub(crate) fn union_arms(
    space: &Space<'_>,
    u: &Union,
    x: &TokenStream,
    bodies: impl Iterator<Item = TokenStream>,
) -> Vec<TokenStream> {
    let mut arms: Vec<(Vec<Ident>, TokenStream)> = vec![];
    let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (variant, body) in u.variants.iter().zip(bodies) {
        let t = resolved_ty(space, &variant.ty);
        let at = *seen.entry((t.to_string(), body.to_string())).or_insert(arms.len());
        if at == arms.len() {
            arms.push((vec![], body));
        }
        arms[at].0.push(pascal_ident(&variant.name));
    }
    arms.iter().map(|(names, body)| quote!(#(Self::#names(#x))|* => #body,)).collect()
}

/// Returns the Rust type of `t` with every alias in it followed to the type behind it, also one that `types.rs` declares
/// for a type like another one and a path of `x-rust-type`. Two types are one for the compiler when these are equal.
pub(crate) fn resolved_ty(space: &Space<'_>, t: &Ty) -> TokenStream {
    let named = |id: TypeId| {
        let def = space.types.get(space.declared(id));
        def.rust_type.as_deref().map_or_else(|| type_ident(&def.name).into_token_stream(), path)
    };
    ty_with(space, &space.expanded(t), &named)
}

/// Returns the Rust type of a string format: the library of the target crate or `String`.
pub(crate) fn format_ty(libs: &FormatLibs, f: Format) -> TokenStream {
    library_ty(libs, f).unwrap_or_else(|| text_ty(f))
}

/// Returns the `runtime::Formatted` alias of `f`: `::honig::UuidStr` and so on.
fn text_ty(f: Format) -> TokenStream {
    let name = match f {
        Format::Uuid => "UuidStr",
        Format::DateTime => "DateTimeStr",
        Format::Date => "DateStr",
        // Honig's `FullTime` stores a time with its offset with any date library (`library_ty`).
        Format::Time => "FullTime",
        Format::DateTimeLocal => "DateTimeLocalStr",
        Format::TimeLocal => "TimeLocalStr",
        Format::Uri => "UriStr",
        Format::UriReference => "UriReferenceStr",
        Format::Iri => "IriStr",
        Format::IriReference => "IriReferenceStr",
        Format::Ipv4Cidr => "Ipv4CidrStr",
        Format::Ipv6Cidr => "Ipv6CidrStr",
        Format::Decimal => "DecimalStr",
        Format::Decimal128 => "Decimal128Str",
        Format::HttpDate => "HttpDateStr",
        Format::Duration => "DurationStr",
        Format::JsonPointer => "JsonPointerStr",
        Format::RelativeJsonPointer => "RelativeJsonPointerStr",
        Format::Regex => "RegexStr",
        Format::UriTemplate => "UriTemplateStr",
        // Each of these has a type of its own in every crate (`library_ty`).
        Format::Ipv4
        | Format::Ipv6
        | Format::Base64Url
        | Format::Char
        | Format::Email
        | Format::IdnEmail
        | Format::Hostname
        | Format::IdnHostname => return quote!(String),
    };
    let name = ident(name);
    quote!(::honig::#name)
}

/// Returns a format that the target crate has no library for. It is a `::honig::Formatted` text, which parses it.
pub(crate) fn untyped(libs: &FormatLibs, f: Format) -> bool {
    library_ty(libs, f).is_none()
}

/// Returns whether a value of `f` is a `::honig::Formatted`: the text as it came, once it is of the format.
pub(crate) fn formatted(libs: &FormatLibs, f: Format) -> bool {
    untyped(libs, f) || matches!(f, Format::Email | Format::IdnEmail | Format::Hostname | Format::IdnHostname)
}

/// Returns the type that a format gets from the standard library, Honig or the library of the target crate.
/// `None` for its text.
fn library_ty(libs: &FormatLibs, f: Format) -> Option<TokenStream> {
    if let Some(named) = libs.named.get(&f) {
        return Some(path(named.path()));
    }
    match (f, libs.uuid, libs.jiff) {
        (Format::Char, ..) => Some(quote!(char)),
        // The type features of Honig re-export their crates.
        (Format::Uri, ..) if libs.url => Some(quote!(::honig::url::Url)),
        (Format::Ipv4Cidr, ..) if libs.ipnet => Some(quote!(::honig::ipnet::Ipv4Net)),
        (Format::Ipv6Cidr, ..) if libs.ipnet => Some(quote!(::honig::ipnet::Ipv6Net)),
        (Format::DateTimeLocal, _, true) => Some(quote!(::honig::jiff::civil::DateTime)),
        // The standard library's addresses encode and decode as their text form.
        (Format::Ipv4, ..) => Some(quote!(std::net::Ipv4Addr)),
        (Format::Ipv6, ..) => Some(quote!(std::net::Ipv6Addr)),
        (Format::Base64Url, ..) => Some(quote!(::honig::Base64Url)),
        // Types that only a valid value can be. The `idn` feature of Honig has them. The description turns it on.
        (Format::Email, ..) => Some(quote!(::honig::EmailStr)),
        (Format::IdnEmail, ..) => Some(quote!(::honig::IdnEmailStr)),
        (Format::Hostname, ..) => Some(quote!(::honig::HostnameStr)),
        (Format::IdnHostname, ..) => Some(quote!(::honig::IdnHostnameStr)),
        // `jiff` has no time with an offset. Honig's stores plain numbers, with or without `jiff`.
        (Format::Time, ..) => Some(quote!(::honig::FullTime)),
        (Format::TimeLocal, _, true) => Some(quote!(::honig::jiff::civil::Time)),
        (Format::Uuid, true, _) => Some(quote!(::honig::uuid::Uuid)),
        (Format::DateTime, _, true) => Some(quote!(::honig::jiff::Timestamp)),
        (Format::Date, _, true) => Some(quote!(::honig::jiff::civil::Date)),
        // Without its library a format is its text. Nothing is lost and nothing is added to the crate.
        (Format::Uuid, false, _)
        | (
            Format::Decimal
            | Format::Decimal128
            | Format::HttpDate
            | Format::Duration
            | Format::UriReference
            | Format::Iri
            | Format::IriReference
            | Format::JsonPointer
            | Format::RelativeJsonPointer
            | Format::Regex
            | Format::UriTemplate
            | Format::Uri
            | Format::Ipv4Cidr
            | Format::Ipv6Cidr,
            ..,
        )
        | (Format::DateTime | Format::Date | Format::DateTimeLocal | Format::TimeLocal, _, false) => None,
    }
}

/// Returns the marker in `::honig::__private::formats::format` of a format whose library type accepts more than the
/// format allows: that module lists them. `None` for text, the standard library's addresses and Honig's own types:
/// those accept only valid values. A type that the table sets parses text that Honig checked first.
fn validated_format(libs: &FormatLibs, f: Format) -> Option<Ident> {
    let checked = libs.named.contains_key(&f)
        || (libs.jiff && matches!(f, Format::DateTime | Format::DateTimeLocal | Format::TimeLocal | Format::Date))
        || (libs.uuid && f == Format::Uuid)
        || (libs.url && f == Format::Uri)
        || (libs.ipnet && matches!(f, Format::Ipv4Cidr | Format::Ipv6Cidr));
    f.marker().filter(|_| checked).map(ident)
}

/// Returns how `t` stores the text of its checked formats: a `::honig::__private::formats::Holds` that decodes it with each text
/// checked before its library parses it. `None` when `t` contains none. Aliases are followed. A named type carries its
/// own.
pub(crate) fn holds(space: &Space<'_>, t: &Ty) -> Option<TokenStream> {
    let c = quote!(::honig::__private::formats);
    match space.types.unalias(t) {
        Ty::Leaf(Leaf::Format(f)) => validated_format(space.libs, *f).map(|m| quote!(#c::Text<#c::format::#m>)),
        Ty::Vec(x) => holds(space, x).map(|h| quote!(#c::Many<#h>)),
        Ty::Array(x, n) => {
            let n = Literal::usize_unsuffixed(*n);
            holds(space, x).map(|h| quote!(#c::Exactly<#h, #n>))
        }
        Ty::Map(x) => holds(space, x).map(|h| quote!(#c::Values<#h>)),
        Ty::Option(x) => holds(space, x).map(|h| quote!(#c::NullAsNone<#h>)),
        Ty::Indirect(x) => holds(space, x).map(|h| quote!(#c::Boxed<#h>)),
        Ty::Tuple(xs) => {
            let each: Vec<Option<TokenStream>> = xs.iter().map(|x| holds(space, x)).collect();
            each.iter().any(Option::is_some).then(|| {
                let each = each.into_iter().map(|h| h.unwrap_or_else(|| quote!(#c::Plain)));
                quote!((#(#each,)*))
            })
        }
        Ty::Leaf(_) => None,
        // A type of yours with limits decodes from JSON that they check first.
        Ty::Named(id) => {
            let def = space.types.get(*id);
            (def.rust_type.is_some() && def.own.limits() != crate::ir::types::Constraints::default()).then(|| {
                let check = format_ident!("{}", pascal_with(&def.name, "Limits"));
                quote!(#c::Json<super::types::#check>)
            })
        }
    }
}

/// Does `t` mention a named type (needs `types`) or a type of Honig such as `::honig::Binary`?
pub(crate) fn mentions(t: &Ty) -> (bool, bool) {
    let runtime = matches!(
        t,
        Ty::Leaf(
            Leaf::Binary
                | Leaf::Decimal
                | Leaf::Decimal128
                | Leaf::Format(
                    Format::Base64Url | Format::Email | Format::IdnEmail | Format::Hostname | Format::IdnHostname
                )
        )
    );
    t.children().iter().map(mentions).fold((matches!(t, Ty::Named(_)), runtime), |a, b| (a.0 || b.0, a.1 || b.1))
}

/// More arguments than this and clippy warns (`too_many_arguments`): a generated function says why it needs them.
const MAX_ARGUMENTS: usize = 7;

/// Returns the `allow` of a function that accepts `count` arguments, past what clippy allows, with `reason`. It goes
/// inside the body: `clippy::allow_attributes` leaves an inner `#![allow]` alone, and an `#[expect]` would fail a crate
/// that raises `too-many-arguments-threshold`.
pub(crate) fn many_arguments(count: usize, reason: &str) -> Option<TokenStream> {
    (count > MAX_ARGUMENTS).then(|| quote!(#![allow(clippy::too_many_arguments, reason = #reason)]))
}

/// Does the type contain a float (and so cannot derive `Eq`)?
pub(crate) fn has_float(space: &Space<'_>, ty: &Ty) -> bool {
    space.has_float(ty)
}

/// Sizes on a 64-bit target written out so that the generated code is the same on every host. That is a pointer or
/// a word, a `String`, `Vec` or `BTreeMap` (three words) and a `serde_json::Value`.
/// How much larger than the next the largest enum variant may be before it is boxed (`clippy::large_enum_variant`
/// warns past 200).
const BOX_MARGIN: usize = 128;

/// Returns which variants to box so that the largest variant is no more than about
/// 128 bytes above the next one. `sizes` contains (unboxed size, boxable part size).
pub(crate) fn box_plan(sizes: &[(usize, Option<usize>)]) -> Vec<bool> {
    let mut boxed = vec![false; sizes.len()];
    if sizes.len() < 2 {
        return boxed;
    }
    loop {
        let eff: Vec<usize> =
            sizes.iter().zip(&boxed).map(|((s, part), b)| if *b { s - part.unwrap_or(0) + WORD } else { *s }).collect();
        let Some((max_i, max)) = eff.iter().copied().enumerate().max_by_key(|(_, s)| *s) else { return boxed };
        let second = eff.iter().enumerate().filter(|(i, _)| *i != max_i).map(|(_, s)| *s).max().unwrap_or(0);
        if max < second + BOX_MARGIN || boxed[max_i] || sizes[max_i].1.is_none_or(|p| p <= WORD) {
            return boxed;
        }
        boxed[max_i] = true;
    }
}

/// Returns a JSON value as an expression building it (no parsing at runtime).
pub(crate) fn json_tokens(v: &serde_json::Value) -> TokenStream {
    match v {
        serde_json::Value::Null => quote!(serde_json::Value::Null),
        serde_json::Value::Bool(b) => quote!(serde_json::Value::Bool(#b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                let l = Literal::i64_suffixed(i);
                quote!(serde_json::Value::from(#l))
            } else if let Some(u) = n.as_u64() {
                let l = Literal::u64_suffixed(u);
                quote!(serde_json::Value::from(#l))
            } else {
                let l = Literal::f64_suffixed(n.as_f64().unwrap_or_default());
                quote!(serde_json::Value::from(#l))
            }
        }
        // `String::new()` for the empty one (clippy `manual_string_new`).
        serde_json::Value::String(t) if t.is_empty() => quote!(serde_json::Value::String(String::new())),
        serde_json::Value::String(t) => {
            let t = lit(t);
            quote!(serde_json::Value::String(#t.to_owned()))
        }
        serde_json::Value::Array(xs) => {
            let xs = xs.iter().map(json_tokens);
            quote!(serde_json::Value::Array(vec![#(#xs),*]))
        }
        serde_json::Value::Object(m) if m.is_empty() => quote!(serde_json::Value::Object(serde_json::Map::new())),
        serde_json::Value::Object(m) => {
            let kv = m.iter().map(|(k, x)| {
                let (k, x) = (lit(k), json_tokens(x));
                quote!((#k.to_owned(), #x))
            });
            quote!(serde_json::Value::Object(serde_json::Map::from_iter([#(#kv),*])))
        }
    }
}

/// Returns the inner lint attributes that every generated file starts with. `deprecated` only when `api` deprecates
/// something. Such items warn where you use them and not inside generated code. `too_many_lines` is the
/// one pedantic lint that the description decides. It depends on how many fields and operations a function walks.
/// `missing_errors_doc` because no generated doc is the generator's own. `derive_partial_eq_without_eq` only when the
/// description refers to a type of yours (`x-rust-type`). `empty_enums` only when it has an object without properties
/// that refuses unknown ones: serde derives an empty enum of its fields. `enum_variant_names` only when an enum's
/// variants share a word, as values that share a prefix do. Clippy checks it in a crate that does not export them.
pub(crate) fn file_allow(
    api: &crate::ir::Api,
    own_types: bool,
    fieldless_closed: bool,
    repeated_words: bool,
) -> TokenStream {
    let deprecated = has_deprecated(api).then(|| quote!(deprecated,));
    let own_types = own_types.then(|| {
        quote! {
            #![allow(
                clippy::derive_partial_eq_without_eq,
                reason = "a type of yours (`x-rust-type`) may not implement `Eq`, so a type that contains one derives no `Eq`"
            )]
        }
    });
    let fieldless_closed = fieldless_closed.then(|| {
        quote! {
            #![allow(
                clippy::empty_enums,
                reason = "serde decodes an object without properties that refuses unknown ones through an empty enum"
            )]
        }
    });
    let repeated_words = repeated_words.then(|| {
        quote! {
            #![allow(
                clippy::enum_variant_names,
                reason = "variants spell the description's values, which may share a word"
            )]
        }
    });
    quote! {
        #own_types
        #fieldless_closed
        #repeated_words
        #![allow(
            #deprecated
            missing_docs,
            reason = "generated from the OpenAPI description, which may leave items undescribed or deprecate them"
        )]
        #![allow(clippy::result_large_err, reason = "`ErrorResponse` is as large as the description's error bodies")]
        #![allow(clippy::too_many_lines, reason = "as long as the description's schemas and operations")]
        #![allow(
            clippy::missing_errors_doc,
            clippy::missing_panics_doc,
            reason = "generated docs contain only the description's own prose"
        )]
        #![allow(
            clippy::doc_link_with_quotes,
            clippy::doc_markdown,
            reason = "generated docs are the description's own prose, whose words are not Rust code"
        )]
        #![allow(
            clippy::disallowed_names,
            clippy::iter_not_returning_iterator,
            clippy::many_single_char_names,
            clippy::module_inception,
            clippy::should_implement_trait,
            clippy::similar_names,
            clippy::struct_excessive_bools,
            clippy::struct_field_names,
            clippy::type_complexity,
            clippy::wrong_self_convention,
            reason = "the description decides its flags, its property and operation names and how deep its maps and lists nest"
        )]
        #![allow(
            clippy::missing_const_for_fn,
            clippy::unnecessary_wraps,
            reason = "a function has one shape for every description, also in a private module"
        )]
        #![allow(
            clippy::zero_sized_map_values,
            reason = "a map whose values have only read-only properties sends `{}` for each key in a request"
        )]
        #![allow(
            clippy::needless_pass_by_value,
            reason = "`from_request` takes a request by value even when the description gives it only `Copy` values to move"
        )]
    }
}

/// Does the description deprecate a schema, property, operation, parameter,
/// response header or security scheme?
pub(crate) fn has_deprecated(api: &crate::ir::Api) -> bool {
    use crate::ir::types::Kind;
    api.types
        .defs
        .iter()
        .any(|d| d.deprecated || matches!(&d.kind, Kind::Struct(s) if s.fields.iter().any(|f| f.deprecated)))
        || api.schemes.iter().any(|s| s.deprecated)
        || api.http.operations.iter().any(|o| {
            o.deprecated
                || o.params.iter().any(|p| p.deprecated)
                || o.responses.iter().any(|r| r.headers.iter().any(|h| h.deprecated))
        })
}

/// Returns the name of the field that stores the other properties of `s`.
pub(crate) fn extra_field(s: &crate::ir::types::Struct) -> String {
    free_field(s, "additional_properties")
}

/// Returns the field name of pattern `i` (from 0) of `s`: `pattern_1`, ..., with `_` added while a property has it.
pub(crate) fn pattern_field(s: &crate::ir::types::Struct, i: usize) -> Ident {
    ident(&free_field(s, &format!("pattern_{}", i + 1)))
}

/// Returns `base`, with `_` added while a property of `s` has that field name.
pub(crate) fn free_field(s: &crate::ir::types::Struct, base: &str) -> String {
    let mut name = base.to_owned();
    while s.fields.iter().any(|f| snake(&f.name) == name) {
        name.push('_');
    }
    name
}

/// Returns `use super::super::types;` when `needed`: a module inside a file of `api` that refers to a generated type.
pub(crate) fn nested_types_import(needed: bool) -> Option<TokenStream> {
    needed.then(|| {
        quote!(
            use super::super::types;
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{WORD, box_plan, lit, validated_format};
    use crate::ir::types::Format;
    use crate::settings::FormatLibs;

    /// `uuid` checks the text of a uuid before it parses it, and of no other format.
    #[test]
    fn the_uuid_library_checks_only_uuids() {
        let libs = FormatLibs { uuid: true, ..FormatLibs::default() };
        assert!(validated_format(&libs, Format::Uuid).is_some());
        assert!(validated_format(&libs, Format::DateTime).is_none());
    }

    /// The largest variant is boxed while it stays 128 bytes or more above the next one and has a part to box.
    #[test]
    fn only_a_variant_far_above_the_next_is_boxed() {
        assert_eq!(box_plan(&[(400, Some(380)), (40, None)]), [true, false]);
        assert_eq!(box_plan(&[(160, Some(150)), (40, None)]), [false, false], "less than 128 bytes above");
        assert_eq!(box_plan(&[(168, Some(160)), (40, None)]), [true, false], "exactly 128 bytes above");
        assert_eq!(box_plan(&[(400, None), (40, Some(32))]), [false, false], "nothing to box");
        assert_eq!(box_plan(&[(400, Some(WORD)), (40, None)]), [false, false], "boxing a word saves nothing");
        assert_eq!(box_plan(&[(400, Some(380))]), [false], "one variant");
        let both = box_plan(&[(600, Some(580)), (400, Some(380)), (40, None)]);
        assert_eq!(both, [true, true, false], "the next largest is boxed in turn");
    }

    #[test]
    fn literals_escape_everything() {
        assert_eq!(lit("a\"b\\c\n*/").to_string(), r#""a\"b\\c\n*/""#);
    }

    /// A type refers to a generated type or a runtime one when anything it contains does.
    #[test]
    fn a_type_mentions_what_it_holds() {
        use crate::ir::types::{Leaf, Ty};
        use crate::tests::common;
        let doc = common::spec(
            "3.1.0",
            &serde_json::json!({}),
            &serde_json::json!({"schemas": {"Product": {"type": "object"}}}),
        );
        let (api, _) = common::build(&doc, &[]);
        let (id, _) = api.types.iter().next().expect("Product");
        let named = Ty::Named(id);
        assert_eq!(super::mentions(&Ty::Vec(Box::new(named.clone()))), (true, false));
        assert_eq!(super::mentions(&Ty::Vec(Box::new(Ty::Leaf(Leaf::Binary)))), (false, true));
        assert_eq!(super::mentions(&Ty::Tuple(vec![named, Ty::Leaf(Leaf::Binary)])), (true, true));
        assert_eq!(super::mentions(&Ty::Vec(Box::new(Ty::Leaf(Leaf::String)))), (false, false));
    }
}
