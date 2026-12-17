//! `unevaluatedProperties` and `unevaluatedItems`: the names and items that no other keyword evaluates.

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use super::expr::{decode_check, name_matches, pattern_static};
use crate::emit::rust::syntax::lit;
use crate::ir::types::{Evaluated, EvaluatedItems, Leftover};

/// Returns `unevaluatedProperties` on the object in `json`: each name that `ev` does not evaluate is refused, or
/// decodes as the type of the schema of `leftover`. A branch that evaluates names decodes the value once, before the
/// names.
pub(super) fn unevaluated_checks(
    ev: &Evaluated,
    leftover: Leftover,
    ty: &dyn Fn(usize) -> TokenStream,
    path: &TokenStream,
) -> TokenStream {
    // A schema that evaluates every name leaves none.
    if ev.all {
        return TokenStream::new();
    }
    let mut flags = vec![];
    let evaluated = evaluated_expr(ev, ty, path, &mut flags);
    let (binding, check) = match leftover {
        Leftover::Refused => (
            quote!(name),
            quote!(::honig::__private::violation(out, &::honig::__private::InstanceLocation::Key(#path, name), ::honig::__private::Keyword::UnevaluatedProperties, "is not allowed (unevaluatedProperties)");),
        ),
        Leftover::Schema(n) => {
            let t = ty(n);
            (
                quote!((name, item)),
                decode_check(&quote!(item), &t, &quote!(&::honig::__private::InstanceLocation::Key(#path, name))),
            )
        }
    };
    let names = match leftover {
        Leftover::Refused => quote!(object.map(|(name, _)| name)),
        Leftover::Schema(_) => quote!(object),
    };
    let body = match evaluated {
        Some(evaluated) => quote!(if !(#evaluated) { #check }),
        None => check,
    };
    quote! {
        if let Some(object) = json.as_object() {
            #(#flags)*
            for #binding in #names {
                #body
            }
        }
    }
}

/// Returns `unevaluatedItems` on the list in `json`: each item that `ev` does not evaluate is refused, or decodes as
/// the type of the schema of `leftover`.
pub(super) fn unevaluated_item_checks(
    ev: &EvaluatedItems,
    leftover: Leftover,
    ty: &dyn Fn(usize) -> TokenStream,
    path: &TokenStream,
) -> TokenStream {
    if ev.all {
        return TokenStream::new();
    }
    let mut flags = vec![];
    let evaluated = evaluated_item_expr(ev, ty, &mut flags);
    let check = match leftover {
        Leftover::Refused => {
            quote!(::honig::__private::violation(out, &::honig::__private::InstanceLocation::Index(#path, i), ::honig::__private::Keyword::UnevaluatedItems, "is not allowed (unevaluatedItems)");)
        }
        Leftover::Schema(n) => {
            let t = ty(n);
            decode_check(&quote!(item), &t, &quote!(&::honig::__private::InstanceLocation::Index(#path, i)))
        }
    };
    // Only `prefixItems` evaluated: the items after them are the rest.
    let (items, evaluated) = if ev.contains.is_empty() && ev.branches.is_empty() && ev.prefix > 0 {
        let prefix = Literal::usize_unsuffixed(ev.prefix);
        (quote!(items.iter().enumerate().skip(#prefix)), None)
    } else {
        (quote!(items.iter().enumerate()), evaluated)
    };
    let body = match &evaluated {
        Some(evaluated) => quote!(if !(#evaluated) { #check }),
        None => check,
    };
    // The item is bound only where a decode uses it.
    let uses_item = matches!(leftover, Leftover::Schema(_)) || (evaluated.is_some() && decodes_item(ev));
    let binding = if uses_item { quote!((i, item)) } else { quote!((i, _)) };
    quote! {
        if let Some(items) = json.as_array() {
            #(#flags)*
            for #binding in #items {
                #body
            }
        }
    }
}

/// Returns whether item `i` (`item`) is evaluated by `ev`, as an expression, or `None` when no item is. Each branch
/// adds its decode, run once, to `flags`.
fn evaluated_item_expr(
    ev: &EvaluatedItems,
    ty: &dyn Fn(usize) -> TokenStream,
    flags: &mut Vec<TokenStream>,
) -> Option<TokenStream> {
    if ev.all {
        return Some(quote!(true));
    }
    let mut parts = vec![];
    if ev.prefix > 0 {
        let prefix = Literal::usize_unsuffixed(ev.prefix);
        parts.push(quote!(i < #prefix));
    }
    for n in &ev.contains {
        let t = ty(*n);
        parts.push(quote!(item.matches::<#t>()));
    }
    for (n, decodes, branch) in &ev.branches {
        let Some(inner) = evaluated_item_expr(branch, ty, flags) else { continue };
        parts.push(branch_part(&ty(*n), *decodes, branch.all, &inner, flags));
    }
    or_expr(&parts)
}

/// Returns the part of a branch of type `t` that applies when it `decodes` (else when it does not): its decode goes to
/// `flags`, run once, and `inner` applies within it unless the branch evaluates `all`.
fn branch_part(
    t: &TokenStream,
    decodes: bool,
    all: bool,
    inner: &TokenStream,
    flags: &mut Vec<TokenStream>,
) -> TokenStream {
    let flag = quote::format_ident!("matched_{}", flags.len());
    flags.push(quote!(let #flag = json.matches::<#t>();));
    let flag = if decodes { quote!(#flag) } else { quote!(!#flag) };
    if all { flag } else { quote!(#flag && (#inner)) }
}

/// Does the expression of `evaluated_item_expr` for `ev` decode the item: a `contains`, also in a branch?
fn decodes_item(ev: &EvaluatedItems) -> bool {
    !ev.all && (!ev.contains.is_empty() || ev.branches.iter().any(|(_, _, branch)| decodes_item(branch)))
}

/// Returns `parts` joined by `||`, or `None` when there are none.
fn or_expr(parts: &[TokenStream]) -> Option<TokenStream> {
    (!parts.is_empty()).then(|| quote!(#(#parts)||*))
}

/// Returns whether `name` is evaluated by `ev`, as an expression, or `None` when no name is. Each branch adds its
/// decode, run once, to `flags`.
fn evaluated_expr(
    ev: &Evaluated,
    ty: &dyn Fn(usize) -> TokenStream,
    path: &TokenStream,
    flags: &mut Vec<TokenStream>,
) -> Option<TokenStream> {
    if ev.all {
        return Some(quote!(true));
    }
    let mut parts = vec![];
    if !ev.names.is_empty() {
        // Two members may declare one name: each is listed once.
        let mut seen = std::collections::BTreeSet::new();
        let names = ev.names.iter().filter(|n| seen.insert(n.as_str())).map(|n| lit(n));
        parts.push(quote!(matches!(name, #(#names)|*)));
    }
    for p in &ev.patterns {
        let re = pattern_static(p);
        parts.push(name_matches(&re, path));
    }
    for (n, decodes, branch) in &ev.branches {
        let Some(inner) = evaluated_expr(branch, ty, path, flags) else { continue };
        parts.push(branch_part(&ty(*n), *decodes, branch.all, &inner, flags));
    }
    or_expr(&parts)
}
