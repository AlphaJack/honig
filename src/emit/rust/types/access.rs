//! What a union offers beside its variants: `From` each branch, and a getter of a property that every branch has.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::quote;

use super::defaults::field_default;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{pascal_ident, snake_ident, ty, type_ident, union_arms};
use crate::ir::types::{Field, Kind, Leaf, Struct, Ty, TypeDef, Union, UnionMode};

/// The methods of the traits that a union implements. An inherent method of that name would hide the trait's.
const TRAIT_METHODS: [&str; 17] = [
    "borrow",
    "borrow_mut",
    "clone",
    "clone_from",
    "clone_into",
    "deserialize",
    "eq",
    "fmt",
    "from",
    "into",
    "ne",
    "serialize",
    "to_owned",
    "to_string",
    "try_from",
    "try_into",
    "type_id",
];

/// Returns `From<Branch>` for each branch when no two branches have one Rust type, and a getter of each property that
/// every branch has with one Rust type and a value. `open`: the union also stores a value that no branch accepts, which
/// has no property to return.
pub(super) fn union_access(space: &Space<'_>, def: &TypeDef, u: &Union, open: bool) -> TokenStream {
    let n = type_ident(&def.name);
    let distinct = has_froms(space, def, u);
    // A boxed variant takes its branch as it is and boxes it.
    let froms = u.variants.iter().filter(|_| distinct).map(|v| {
        let (variant, t) = (pascal_ident(&v.name), ty(space, unboxed(&v.ty), false));
        let branch = if matches!(v.ty, Ty::Indirect(_)) { quote!(Box::new(branch)) } else { quote!(branch) };
        quote! {
            impl From<#t> for #n {
                fn from(branch: #t) -> Self {
                    Self::#variant(#branch)
                }
            }
        }
    });
    let fields = if open { vec![] } else { shared(space, u) };
    // A field read through a `Box` derefs it, which no `const fn` can.
    let constness = (!u.variants.iter().any(|v| matches!(v.ty, Ty::Indirect(_)))).then(|| quote!(const));
    let getters: Vec<_> = fields
        .into_iter()
        .map(|(f, t)| {
            let name = snake_ident(&f.name);
            // A `Copy` value is never dearer than a reference to it.
            let (t, by, view) = if is_copy(space, &f.ty) {
                (t, quote!(), quote!())
            } else {
                match space.types.unalias(&f.ty) {
                    Ty::Leaf(Leaf::String) => (quote!(&str), quote!(), quote!(.as_str())),
                    Ty::Vec(item) => {
                        let item = ty(space, item, false);
                        (quote!(&[#item]), quote!(), quote!(.as_slice()))
                    }
                    Ty::Leaf(_)
                    | Ty::Named(_)
                    | Ty::Array(..)
                    | Ty::Tuple(_)
                    | Ty::Map(_)
                    | Ty::Option(_)
                    | Ty::Indirect(_) => (quote!(&#t), quote!(&), quote!()),
                }
            };
            let arms = union_arms(space, u, &quote!(branch), u.variants.iter().map(|_| quote!(#by branch.#name #view)));
            quote! {
                #[must_use]
                pub #constness fn #name(&self) -> #t {
                    match self {
                        #(#arms)*
                    }
                }
            }
        })
        .collect();
    let getters = (!getters.is_empty()).then(|| quote!(impl #n { #(#getters)* }));
    quote!(#(#froms)* #getters)
}

/// Returns whether the union `def` gets `From<Branch>` for each branch: neither the struct of a union whose branches match
/// together nor a type of your own does.
fn has_froms(space: &Space<'_>, def: &TypeDef, u: &Union) -> bool {
    if u.mode == UnionMode::Every || def.rust_type.is_some() {
        return false;
    }
    // An alias is the type behind it: two aliases of `String` would be two `From<String>`.
    let types: Vec<String> =
        u.variants.iter().map(|v| ty(space, space.types.unalias(unboxed(&v.ty)), false).to_string()).collect();
    types.iter().collect::<BTreeSet<_>>().len() == types.len() && !types.contains(&type_ident(&def.name).to_string())
}

/// Returns the Rust type of each branch that converts into the union `t` through `From`: none when `t` is no union or
/// two of its branches have one Rust type.
pub(crate) fn branch_types(space: &Space<'_>, t: &Ty) -> Vec<TokenStream> {
    let Ty::Named(id) = space.types.unalias(t) else { return vec![] };
    let def = space.types.get(*id);
    let Kind::Union(u) = &def.kind else { return vec![] };
    if !has_froms(space, def, u) {
        return vec![];
    }
    u.variants.iter().map(|v| ty(space, unboxed(&v.ty), true)).collect()
}

/// Returns the type in the box of a boxed variant, or `t`.
fn unboxed(t: &Ty) -> &Ty {
    if let Ty::Indirect(inner) = t { inner } else { t }
}

/// Is the generated type of `t` `Copy`: a number, a `bool`, a closed enum, a `const` or a checked number?
pub(crate) fn is_copy(space: &Space<'_>, t: &Ty) -> bool {
    match space.types.unalias(t) {
        Ty::Leaf(Leaf::Bool | Leaf::Int(_) | Leaf::F32 | Leaf::F64 | Leaf::Unit) => true,
        Ty::Option(t) => is_copy(space, t),
        Ty::Named(id) => {
            let def = space.types.get(*id);
            def.rust_type.is_none()
                && match &def.kind {
                    Kind::StrEnum(_) => !def.lenient,
                    Kind::IntEnum(_) | Kind::Const(_) => true,
                    Kind::Checked(c) => matches!(c.base, Ty::Leaf(Leaf::Int(_) | Leaf::F32 | Leaf::F64)),
                    Kind::Struct(_)
                    | Kind::Union(_)
                    | Kind::Alias(_)
                    | Kind::Newtype(_)
                    | Kind::JsonText(_)
                    | Kind::Pending => false,
                }
        }
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Indirect(_) => false,
    }
}

/// Returns the properties that every branch of `u` stores with a value and one Rust type, with that type. The
/// discriminator is left out: the variant already tells its value.
fn shared<'a>(space: &'a Space<'_>, u: &'a Union) -> Vec<(&'a Field, TokenStream)> {
    let structs: Option<Vec<&Struct>> = u
        .variants
        .iter()
        .map(|v| {
            let Ty::Named(id) = space.types.unalias(unboxed(&v.ty)) else { return None };
            let Kind::Struct(s) = &space.types.get(*id).kind else { return None };
            Some(s)
        })
        .collect();
    let Some((first, rest)) = structs.as_deref().and_then(<[_]>::split_first) else { return vec![] };
    let tag = match &u.mode {
        UnionMode::Tagged { property, .. } => Some(property.as_str()),
        UnionMode::Untagged | UnionMode::ByKind | UnionMode::Every => None,
    };
    let valued = |f: &Field| f.required || field_default(space, f).is_some();
    first
        .fields
        .iter()
        .filter(|f| valued(f) && Some(f.wire.as_str()) != tag && !TRAIT_METHODS.contains(&f.name.snake().as_str()))
        .filter_map(|f| {
            let t = ty(space, &f.ty, false);
            let same = |g: &Field| {
                g.wire == f.wire
                    && g.name == f.name
                    && valued(g)
                    && ty(space, &g.ty, false).to_string() == t.to_string()
            };
            rest.iter().all(|s| s.fields.iter().any(same)).then_some((f, t))
        })
        .collect()
}
