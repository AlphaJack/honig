//! The constructors of a generated struct: `new` and the typestate builders of the `builders` module.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::defaults::{const_default, field_default, is_arg, is_unit, unit_value};
use super::fields::{extra_inits, field_ty, field_ty_in};
use crate::emit::rust::builder::{Builder, Member, Start};
use crate::emit::rust::names::snake;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{ident, is_unit_ty, snake_ident, ty, type_ident};
use crate::ir::types::{Checked, Field, Format, Kind, Leaf, Struct, Ty};

/// Can `new` accept the required fields of `s` by position? Only when it cannot fail and no two of them can swap: no
/// argument is of a checked type, and no two have one type, aliases followed ([`Space::distinct`]). Otherwise the
/// builder is the one constructor.
pub(super) fn new_is_safe(space: &Space<'_>, s: &Struct) -> bool {
    let args: Vec<&Field> = s.fields.iter().filter(|f| is_arg(space, f)).collect();
    space.distinct(&args.iter().map(|f| &f.ty).collect::<Vec<_>>()) && !args.iter().any(|f| holds_checked(space, &f.ty))
}

/// Returns `new(required...)`: every required field without a spec default in document order. The rest start empty or
/// at their spec default. So a struct literal `..Name::new(...)` cannot leave out a required field as
/// `..Default::default()` can.
pub(super) fn struct_new(
    space: &Space<'_>,
    name: &proc_macro2::Ident,
    s: &Struct,
    extra: &proc_macro2::Ident,
) -> TokenStream {
    let arg = |f: &Field| is_arg(space, f);
    let args = s.fields.iter().filter(|f| arg(f)).map(|f| {
        let (n, t) = (snake_ident(&f.name), field_ty(space, f));
        if crate::emit::rust::syntax::converts(space, &f.ty) { quote!(#n: impl Into<#t>) } else { quote!(#n: #t) }
    });
    let inits = s.fields.iter().map(|f| {
        let n = snake_ident(&f.name);
        if arg(f) && crate::emit::rust::syntax::converts(space, &f.ty) {
            quote!(#n: #n.into(),)
        } else if arg(f) {
            quote!(#n,)
        } else if is_unit(space, f) {
            let value = unit_value(space, f, &field_ty(space, f));
            quote!(#n: #value,)
        } else if field_default(space, f).is_some() {
            let default_fn = format_ident!("default_{}", snake(&f.name));
            quote!(#n: Self::#default_fn(),)
        } else if space.types.nullable(&f.ty).is_some() {
            quote!(#n: ::honig::Nullable::Absent,)
        } else {
            quote!(#n: None,)
        }
    });
    let extra_init = extra_inits(s, extra);
    let count = s.fields.iter().filter(|f| arg(f)).count();
    let many = crate::emit::rust::syntax::many_arguments(count, "one argument per required property");
    // `Into::into` is no `const fn`.
    let converts = s.fields.iter().any(|f| arg(f) && crate::emit::rust::syntax::converts(space, &f.ty));
    let constness = (!converts
        && s.fields.iter().all(|f| field_default(space, f).is_none() || const_default(space, f)))
    .then(|| quote!(const));
    quote! {
        impl #name {
            #[must_use]
            pub #constness fn new(#(#args),*) -> Self {
                #many
                Self { #(#inits)* #extra_init }
            }
        }
    }
}

/// Returns the `builders` module. Builders sit in a module of their own: `builders::User` cannot clash with a schema
/// named `UserBuilder`. A builder gets the name of its type: the types are named through `types::`.
pub(super) fn builders_mod(builders: &[TokenStream], names_types: bool) -> Option<TokenStream> {
    let types_import = crate::emit::rust::syntax::nested_types_import(names_types);
    (!builders.is_empty()).then(|| {
        quote! {
            pub mod builders {
                #types_import
                #(#builders)*
            }
        }
    })
}

/// Does `t` contain a value that only parsing makes: a checked type, the text of a format without its
/// library, a mail address or host name, or one of them in a list, map, option or box? Each such field needs a `?`,
/// which a builder gathers into one. Other fields build with `new` and struct update.
fn holds_checked(space: &Space<'_>, t: &Ty) -> bool {
    match t {
        Ty::Named(id) => match &space.types.get(*id).kind {
            Kind::Checked(_) => true,
            Kind::Alias(x) => holds_checked(space, x),
            Kind::Struct(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Union(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Pending => false,
        },
        Ty::Leaf(Leaf::Format(f)) => {
            crate::emit::rust::syntax::untyped(space.libs, *f)
                || (!space.libs.named.contains_key(f)
                    && matches!(f, Format::Email | Format::IdnEmail | Format::Hostname | Format::IdnHostname))
        }
        Ty::Leaf(_) => false,
        Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Option(_) | Ty::Indirect(_) => {
            t.children().iter().any(|c| holds_checked(space, c))
        }
    }
}

/// Does a field of `s` that its builder accepts refer to a generated type? Then the builder refers to it through
/// `types::`. A required `const` it fills itself.
pub(super) fn names_types(_space: &Space<'_>, s: &Struct) -> bool {
    s.fields.iter().any(|f| crate::emit::rust::syntax::mentions(&f.ty).0)
}

/// Returns the builder of a checked type whose base is a struct, and whether it refers to a generated type. A struct
/// whose schema checks the whole value builds through its fields.
pub(super) fn checked_builder(
    space: &Space<'_>,
    name: &proc_macro2::Ident,
    c: &Checked,
) -> Option<(TokenStream, bool)> {
    let Ty::Named(shape) = &c.base else { return None };
    let Kind::Struct(s) = &space.types.get(*shape).kind else { return None };
    let fields = type_ident(&space.types.get(*shape).name);
    let names_types = names_types(space, s);
    Some((builder(space, name, &fields, s), names_types))
}

/// Does a setter of type `t` parse its value? A checked type, a format or a decimal parses text, so its builder keeps
/// the first value that does not parse. A setter of any other type converts with `Into` and cannot fail.
pub(crate) fn parses(space: &Space<'_>, t: &Ty) -> bool {
    match space.types.unalias(t) {
        Ty::Option(x) | Ty::Indirect(x) => parses(space, x),
        Ty::Named(id) => matches!(space.types.get(*id).kind, Kind::Checked(_)),
        Ty::Leaf(Leaf::Format(_) | Leaf::Decimal | Leaf::Decimal128) => true,
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Map(_) | Ty::Tuple(_) => false,
    }
}

/// Returns the builder of `name` for the `builders` module: a typestate builder over the fields of `shape`.
/// It accepts each property by name; `build` exists once every required one is set. `shape` is the struct that contains
/// the fields: `name` itself, or the fields of a checked type whose `try_from` then checks the whole value. A builder
/// whose setters cannot fail and whose value has no rule across its fields is `plain`: `build` returns the value.
pub(super) fn builder(
    space: &Space<'_>,
    name: &proc_macro2::Ident,
    shape: &proc_macro2::Ident,
    s: &Struct,
) -> TokenStream {
    let required = s
        .fields
        .iter()
        .filter(|f| is_arg(space, f))
        .map(|f| Member::new(&f.name, field_ty_in(space, f, true), &f.wire).required_option(f.ty.is_option()));
    let optional = s.fields.iter().filter(|f| !is_arg(space, f) && !is_unit(space, f)).map(|f| {
        let member = |t| Member::new(&f.name, t, &f.wire).deprecated(f.deprecated).unit(is_unit_ty(space, &f.ty));
        if field_default(space, f).is_some() {
            let default_fn = format_ident!("default_{}", snake(&f.name));
            match space.types.nullable(&f.ty) {
                Some(inner) => member(ty(space, &f.ty, true))
                    .optional_option(ty(space, inner, true), quote!(super::#shape::#default_fn())),
                None => member(ty(space, &f.ty, true)).optional(Start::Call(quote!(super::#shape::#default_fn))),
            }
        } else if f.required {
            member(ty(space, &f.ty, true)).optional(Start::Default)
        } else if let Some(inner) = space.types.nullable(&f.ty) {
            member(ty(space, inner, true)).nullable()
        } else {
            member(ty(space, f.ty.non_null(), true)).option()
        }
    });
    let units = s.fields.iter().filter(|f| !is_arg(space, f) && is_unit(space, f)).map(|f| {
        let (n, value) = (snake_ident(&f.name), unit_value(space, f, &field_ty_in(space, f, true)));
        quote!(#n: #value,)
    });
    let extra = ident(&crate::emit::rust::syntax::extra_field(s));
    let extras = extra_inits(s, &extra);
    let fixed = quote!(#(#units)* #extras);
    let outer = (name != shape).then(|| quote!(super::#name));
    let plain = outer.is_none() && !s.fields.iter().any(|f| parses(space, &f.ty));
    let members = required.chain(optional).collect();
    Builder { name: name.clone(), target: quote!(super::#shape), outer, plain, members, fixed }.tokens()
}
