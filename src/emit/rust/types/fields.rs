//! The fields of a generated struct: their kinds, names and types, and the fields of undeclared names.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::defaults::field_default;
use crate::emit::rust::names::snake;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, holds, lit, snake_ident, ty};
use crate::ir::types::{Field, Presence, Struct, Ty};

/// Returns one field of `::honig::object!`: its kind, its name and its type, with the serde attributes that its kind
/// does not imply (a rename, a spec default, a reader of a library format).
pub(super) fn field(space: &Space<'_>, f: &Field, owner: &str) -> TokenStream {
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
        let default_path = lit(&format!("{owner}::default_{}", snake(&f.name)));
        let read = checked(&f.ty, "").map(|r| quote!(, #r));
        return plain(quote!(default = #default_path #read));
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
pub(super) fn holds_text(space: &Space<'_>, t: &Ty) -> Option<String> {
    holds(space, t).map(|h| h.to_string().replace(' ', ""))
}

/// Returns the empty undeclared-properties map.
fn no_extra(extra: &proc_macro2::Ident) -> TokenStream {
    quote!(#extra: std::collections::BTreeMap::new(),)
}

/// Returns the Rust type of a struct field. It is its own when required or defaulted. Otherwise it is `Option` or
/// `::honig::Nullable` when it also accepts `null`.
pub(super) fn field_ty(space: &Space<'_>, f: &Field) -> TokenStream {
    field_ty_in(space, f, false)
}

/// Returns [`field_ty`] with named types as `types::Name` when `qualify`.
pub(super) fn field_ty_in(space: &Space<'_>, f: &Field, qualify: bool) -> TokenStream {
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
pub(super) fn pattern_fields(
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
        let (field, t) = (crate::emit::rust::syntax::pattern_field(s, i), ty(space, t, false));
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
pub(super) fn extra_inits(s: &Struct, extra: &proc_macro2::Ident) -> Option<TokenStream> {
    if s.patterns.is_empty() {
        return s.additional.is_some().then(|| no_extra(extra));
    }
    let maps = (0..s.patterns.len()).map(|i| crate::emit::rust::syntax::pattern_field(s, i));
    let other = if s.additional.is_some() {
        quote!(std::collections::BTreeMap::new())
    } else {
        quote!(::honig::__private::Closed)
    };
    Some(quote!(#(#maps: std::collections::BTreeMap::new(),)* #extra: #other,))
}
