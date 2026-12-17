//! The values that generated code passes by their field name: parameters and response headers.

use proc_macro2::TokenStream;
use quote::quote;

use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{snake_ident, ty};
use crate::ir::http::{Param, ResponseHeader};
use crate::ir::names::Name;
use crate::ir::types::Ty;

/// A value that generated code passes by its field name: a parameter or a response header.
pub(super) trait Field {
    fn name(&self) -> &Name;
    fn ty(&self) -> &Ty;
    /// The Rust type of the field.
    fn rust_ty(&self, space: &Space<'_>) -> TokenStream {
        ty(space, self.ty(), true)
    }
}

impl Field for Param {
    fn name(&self) -> &Name {
        &self.name
    }
    fn ty(&self) -> &Ty {
        &self.ty
    }
}

impl Field for ResponseHeader {
    fn name(&self) -> &Name {
        &self.name
    }
    fn ty(&self) -> &Ty {
        &self.ty
    }
    fn rust_ty(&self, space: &Space<'_>) -> TokenStream {
        header_ty(space, self)
    }
}

/// Returns the Rust type of the field of the response header `h`.
pub(crate) fn header_ty(space: &Space<'_>, h: &ResponseHeader) -> TokenStream {
    match (crate::emit::rust::http::shared::set_cookie(space, h), &h.ty) {
        (false, t) => ty(space, t, true),
        (true, Ty::Option(_)) => quote!(Option<::honig::SetCookie>),
        (true, _) => quote!(::honig::SetCookie),
    }
}

/// Returns `name: T` of `field`.
pub(super) fn typed_arg(space: &Space<'_>, field: &impl Field) -> TokenStream {
    let (n, t) = (snake_ident(field.name()), field.rust_ty(space));
    quote!(#n: #t)
}
