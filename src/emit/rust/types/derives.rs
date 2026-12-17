//! The `#[derive(...)]` of a generated type: its own and those that the settings add.

use proc_macro2::TokenStream;
use quote::quote;

use super::enums;
use crate::emit::rust::names::type_name;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::has_float;
use crate::ir::types::{Kind, Ty, TypeDef, TypeId};

/// Returns `#[derive(...)]` for the extra derives in the settings of `def` (`*` and its
/// name). Those that the generator already derives for its kind are left out.
pub(super) fn extra_derives(def: &TypeDef, derives: &[(String, Vec<String>)]) -> Option<TokenStream> {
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
        let paths = paths.iter().map(|p| crate::emit::rust::syntax::path(p));
        quote!(#[derive(#(#paths),*)])
    })
}

/// Returns `#[derive(...)]` with `Eq` whenever no float is reachable, and the serde traits of `id` ([`Space::sides`]).
pub(super) fn derives(space: &Space<'_>, id: TypeId, default: bool) -> TokenStream {
    let eq = (!has_float(space, &Ty::Named(id))).then(|| quote!(Eq,));
    let default = default.then(|| quote!(Default,));
    let data = enums::data();
    let serde = space.sides(id).traits();
    quote!(#[derive(#(#data,)* #eq #default #(serde::#serde),*)])
}
