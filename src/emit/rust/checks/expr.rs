//! The token expressions that checks are built from: borrows, receivers, decoding and compiled patterns.

use proc_macro2::TokenStream;
use quote::quote;

use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::lit;
use crate::ir::types::{Leaf, Ty};

/// Returns the value behind `value` (an `&T` expression) for a `Copy` type: a
/// leading `&` goes rather than emitting `*&` (clippy `deref_addrof`).
pub(super) fn deref(value: &TokenStream) -> TokenStream {
    unborrowed(value).unwrap_or_else(|| quote!(*#value))
}

/// Returns `value` without its leading `&`, if it has one.
fn unborrowed(value: &TokenStream) -> Option<TokenStream> {
    let mut tokens = value.clone().into_iter();
    match tokens.next() {
        Some(proc_macro2::TokenTree::Punct(p)) if p.as_char() == '&' => Some(tokens.collect()),
        _ => None,
    }
}

/// Returns the value that the checked `value` wraps, by `AsRef`: a checked string refers to its text as `str`, every
/// other checked type to its base type.
pub(super) fn base_of(space: &Space<'_>, own: &crate::ir::types::Checked, value: &TokenStream) -> TokenStream {
    let base = if matches!(own.base, Ty::Leaf(Leaf::String)) {
        quote!(str)
    } else {
        crate::emit::rust::syntax::ty(space, &own.base, false)
    };
    quote!(::core::convert::AsRef::<#base>::as_ref(#value))
}

/// Returns `value` as a method receiver. Methods auto-borrow. So a leading `&` goes
/// (clippy `needless_borrow`). Other expressions get parentheses.
pub(super) fn receiver(value: &TokenStream) -> TokenStream {
    unborrowed(value).unwrap_or_else(|| {
        let mut tokens = value.clone().into_iter();
        match (tokens.next(), tokens.next()) {
            (Some(proc_macro2::TokenTree::Ident(_)), None) => value.clone(),
            _ => quote!((#value)),
        }
    })
}

/// Returns the check that `value` decodes as `t`: else its error is a violation at `at`.
pub(super) fn decode_check(value: &TokenStream, t: &TokenStream, at: &TokenStream) -> TokenStream {
    quote! {
        if let Err(e) = #value.decode_ref::<#t>() {
            ::honig::__private::violation_of(out, #at, "", e);
        }
    }
}

/// Returns `&RE`: the `static` pattern of one check site, compiled on first use.
pub(super) fn pattern_static(pattern: &str) -> TokenStream {
    let p = lit(pattern);
    pattern_static_of(&quote!(#p))
}

/// Returns `&RE` compiled from `text`, an expression of type `&'static str`.
pub(super) fn pattern_static_of(text: &TokenStream) -> TokenStream {
    quote!({ static RE: ::honig::__private::Pattern = ::honig::__private::Pattern::new(#text); &RE })
}

/// Returns whether the property `name` under `path` matches the pattern static `re`. A match that stops records why.
pub(super) fn name_matches(re: &TokenStream, path: &TokenStream) -> TokenStream {
    quote!(::honig::__private::pattern_matches(out, &::honig::__private::InstanceLocation::Key(#path, name), #re, name))
}

#[cfg(test)]
mod tests {
    use quote::quote;

    /// A receiver drops a leading `&` (methods auto-borrow) and puts any other expression of several tokens in
    /// parentheses.
    #[test]
    fn a_receiver_drops_its_borrow_and_groups_the_rest() {
        assert_eq!(super::receiver(&quote!(&value)).to_string(), "value");
        assert_eq!(super::receiver(&quote!(value)).to_string(), "value");
        assert_eq!(super::receiver(&quote!(a.b())).to_string(), "(a . b ())");
        assert_eq!(super::receiver(&quote!(*x)).to_string(), "(* x)");
    }

    /// A `Copy` value behind a borrow drops its `&`. Any other expression is dereferenced.
    #[test]
    fn deref_drops_a_borrow() {
        assert_eq!(super::deref(&quote!(&value)).to_string(), "value");
        assert_eq!(super::deref(&quote!(self.n)).to_string(), quote!(*self.n).to_string());
    }
}
