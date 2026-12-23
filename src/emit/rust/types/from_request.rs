//! `from_request` of a response type that `readOnly` or `writeOnly` split from its request type: the request moves
//! in, and the properties that only a response has are the other arguments.

use std::collections::BTreeSet;

use proc_macro2::{Ident, TokenStream};
use quote::quote;

use super::access::unboxed;
use super::defaults::field_default;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{pascal_ident, snake_ident, ty, type_ident};
use crate::ir::types::{Field, Kind, Struct, Ty, TypeId};

/// The arguments of a `from_request` beside the request: each name with its type.
type Args = Vec<(Ident, TokenStream)>;

/// Returns `impl T { fn from_request }` for the response type `id`, when it can move every value of its request type
/// and takes no two arguments of one type. A union gets it when each of its branches does with the same arguments.
pub(super) fn from_request(space: &Space<'_>, id: TypeId) -> Option<TokenStream> {
    let request = (*space.types.request_of.get(id.index())?)?;
    let def = space.types.get(id);
    let (n, r) = (type_ident(&def.name), type_ident(&space.types.get(request).name));
    // A request with no value to move is taken and dropped.
    let mut request_arg = quote!(request);
    let (args, body) = match &def.kind {
        Kind::Struct(s) => {
            let Kind::Struct(req) = &space.types.get(request).kind else { return None };
            let (args, moved) = struct_parts(space, s, req)?;
            if moved.is_empty() {
                request_arg = quote!(_);
            }
            let names: Vec<&Ident> = args.iter().map(|(name, _)| name).collect();
            (args.clone(), quote!(Self { #(#names,)* #(#moved: request.#moved,)* }))
        }
        Kind::Union(u) => {
            let Kind::Union(req) = &space.types.get(request).kind else { return None };
            let branches: Option<Vec<_>> = u
                .variants
                .iter()
                .zip(&req.variants)
                .map(|(v, w)| {
                    let (t, args) = branch_args(space, unboxed(&v.ty))?;
                    Some((pascal_ident(&v.name), pascal_ident(&w.name), t, args))
                })
                .collect();
            let branches = branches.filter(|b| b.len() == req.variants.len())?;
            let args = branches.first()?.3.clone();
            let same = |a: &[(Ident, TokenStream)]| {
                a.iter()
                    .map(|(n, t)| (n.to_string(), t.to_string()))
                    .eq(args.iter().map(|(n, t)| (n.to_string(), t.to_string())))
            };
            if !branches.iter().all(|(_, _, _, a)| same(a)) {
                return None;
            }
            let names: Vec<&Ident> = args.iter().map(|(name, _)| name).collect();
            // Each branch is an object, which a variant boxes.
            let arms = branches.iter().map(|(variant, branch, t, _)| {
                quote!(#r::#branch(branch) => Self::#variant(Box::new(#t::from_request(*branch, #(#names),*))),)
            });
            (args.clone(), quote!(match request { #(#arms)* }))
        }
        Kind::StrEnum(_)
        | Kind::IntEnum(_)
        | Kind::Alias(_)
        | Kind::Newtype(_)
        | Kind::JsonText(_)
        | Kind::Const(_)
        | Kind::Checked(_)
        | Kind::Pending => return None,
    };
    let params = args.iter().map(|(name, t)| quote!(#name: #t));
    Some(quote! {
        impl #n {
            #[must_use]
            pub fn from_request(#request_arg: #r, #(#params),*) -> Self {
                #body
            }
        }
    })
}

/// Returns the name of the branch type `t` and the arguments of its `from_request`.
fn branch_args(space: &Space<'_>, t: &Ty) -> Option<(Ident, Args)> {
    let Ty::Named(id) = space.types.unalias(t) else { return None };
    let request = (*space.types.request_of.get(id.index())?)?;
    let (Kind::Struct(s), Kind::Struct(req)) = (&space.types.get(*id).kind, &space.types.get(request).kind) else {
        return None;
    };
    struct_parts(space, s, req).map(|(args, _)| (type_ident(&space.types.get(*id).name), args))
}

/// Returns the arguments of `from_request` (the properties that only the response `s` has) and the fields that move
/// from the request `req`. `None` when a shared field has another type, an argument is optional, two arguments have
/// one type, or a map of undeclared properties would be lost.
fn struct_parts(space: &Space<'_>, s: &Struct, req: &Struct) -> Option<(Args, Vec<Ident>)> {
    // The request type is a copy of `s` with other fields: it has the same map of undeclared properties.
    if s.additional.is_some() || !s.patterns.is_empty() {
        return None;
    }
    let shape = |f: &Field| (ty(space, &f.ty, false).to_string(), f.required, field_default(space, f).is_some());
    let (mut args, mut moved) = (vec![], vec![]);
    for f in &s.fields {
        match req.fields.iter().find(|g| g.wire == f.wire) {
            Some(g) if shape(g) == shape(f) => moved.push(snake_ident(&f.name)),
            None if f.required && field_default(space, f).is_none() => {
                args.push((
                    snake_ident(&f.name),
                    ty(space, &f.ty, false),
                    ty(space, space.types.unalias(&f.ty), false),
                ));
            }
            // A field of another type, or one that only the response has and that is optional.
            Some(_) | None => return None,
        }
    }
    let args_len = args.len();
    // An alias is the type behind it: two arguments of one type could swap.
    let types: BTreeSet<String> = args.iter().map(|(_, _, behind)| behind.to_string()).collect();
    let named_request = args.iter().any(|(name, _, _)| name == "request");
    let args = args.into_iter().map(|(name, t, _)| (name, t)).collect();
    (types.len() == args_len && !named_request).then_some((args, moved))
}
