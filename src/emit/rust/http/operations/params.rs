//! The `Params` struct of an operation: its constructor, setters, builder and constants.

use proc_macro2::TokenStream;
use quote::quote;

use super::fields::Field;
use super::responses::with_media_doc;
use crate::emit::rust::builder::{Builder, Member, Start};
use crate::emit::rust::http::shared::{
    blob, body_ty, chooses_media, chooses_part_types, content_ty, eq_derive, is_const, is_required_param, media_enum,
    media_field, media_init, param_init, param_start, part_types_field, part_types_init, server_url,
};
use crate::emit::rust::names::snake;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{
    builder_setter, converts, doc_opt, ident, is_unit_ty, lit, mentions, pascal_ident, snake_ident, ty,
};
use crate::emit::rust::types::{owns_text, parses};
use crate::ir::http::{Location, Operation, Param};
use crate::ir::names::Name;
use crate::ir::types::{Kind, Leaf, Ty};

/// Returns what the params builder starts optional parameter `p` at. A default that calls `to_owned` waits until
/// `build` needs it, and an empty string is the `Default`: clippy refuses both as an argument of `unwrap_or`.
fn builder_start(space: &Space<'_>, p: &Param) -> Start {
    let start = param_start(space, p);
    match &p.default {
        Some(serde_json::Value::String(s)) if s.is_empty() && *space.types.unalias(&p.ty) == Ty::Leaf(Leaf::String) => {
            Start::Default
        }
        Some(d) if owns_text(space, &p.ty, d) => Start::Call(quote!(|| #start)),
        Some(_) | None => Start::Value(start),
    }
}

/// Returns an argument of `Params::new`: it accepts anything that converts into it when [`converts`].
fn new_arg(space: &Space<'_>, p: &Param) -> TokenStream {
    let (n, t) = (snake_ident(&p.name), p.rust_ty(space));
    if converts(space, &p.ty) { quote!(#n: impl Into<#t>) } else { quote!(#n: #t) }
}

/// Returns `Params::new(path..., body)`: the path parameters in URL-template order, then a required body. Everything
/// else starts at its default. With no arguments `Default` calls it.
pub(crate) fn params_new(space: &Space<'_>, op: &Operation) -> TokenStream {
    let is_arg = |p: &Param| is_required_param(space, p);
    let args = new_args(space, op);
    let (body, body_arg) = new_body(space, op).unzip();
    let count = args.len() + usize::from(body.is_some());
    let arg_list = args.iter().map(|p| new_arg(space, p));
    let blob = op.body.as_ref().is_some_and(|b| b.required && matches!(&b.contents[..], [c] if blob(c)));
    let into = |p: &Param| converts(space, &p.ty);
    let inits = op.params.iter().map(|p| {
        let n = snake_ident(&p.name);
        if is_arg(p) && into(p) {
            return quote!(#n: #n.into(),);
        }
        if is_arg(p) {
            return quote!(#n,);
        }
        param_init(space, p, &n)
    });
    let body_init = op.body.as_ref().map(|b| match (b.required, blob) {
        (true, true) => quote!(body: body.into(),),
        (true, false) => quote!(body,),
        (false, _) => quote!(body: None,),
    });
    let part_types_init = part_types_init(op);
    let media_init = media_init(op);
    let all_args = arg_list.chain(body_arg);
    let many = crate::emit::rust::syntax::many_arguments(count, "one argument per required parameter");
    // Every other field starts as `None`: nothing to evaluate at run time.
    // `Into::into` is no `const fn`.
    let converts = blob || args.iter().any(|p| into(p));
    let constness =
        (!converts && op.params.iter().filter(|p| !is_arg(p)).all(|p| const_default(space, p))).then(|| quote!(const));
    let default = (count == 0).then(|| quote!(::honig::default_from_new!(Params);));
    let setters = params_setters(space, op);
    quote! {
        impl Params {
            #[must_use]
            pub #constness fn new(#(#all_args),*) -> Self {
                #many
                Self { #(#inits)* #body_init #part_types_init #media_init }
            }
            #setters
        }
        #default
    }
}

/// Returns a method of `Params` per optional value: each sets it and returns the `Params`.
fn params_setters(space: &Space<'_>, op: &Operation) -> TokenStream {
    // A `const` has no setter: its one value is already set.
    let setters = op.params.iter().filter(|p| !is_required_param(space, p) && !is_const(space, &p.ty)).map(|p| {
        let (n, set) = (snake_ident(&p.name), builder_setter(&p.name));
        let t = ty(space, p.ty.non_null(), true);
        let (arg, value) = if converts(space, p.ty.non_null()) { (quote!(impl Into<#t>), quote!(value.into())) } else { (t, quote!(value)) };
        let value = if p.ty.is_option() { quote!(Some(#value)) } else { value };
        let dep = p.deprecated.then(|| {
            quote!(#[deprecated] #[allow(clippy::allow_attributes, deprecated, reason = "it sets a deprecated parameter")])
        });
        quote! {
            #dep
            #[must_use]
            pub fn #set(mut self, value: #arg) -> Self {
                self.#n = #value;
                self
            }
        }
    });
    let body_setter = op.body.as_ref().filter(|b| !b.required).map(|b| {
        let t = body_ty(space, &b.contents, "Body");
        quote! {
            #[must_use]
            pub fn body(mut self, value: impl Into<#t>) -> Self {
                self.body = Some(value.into());
                self
            }
        }
    });
    let part_types_setter = chooses_part_types(op).then(|| {
        quote! {
            #[must_use]
            pub fn part_types(mut self, value: ::honig::PartTypes) -> Self {
                self.part_types = value;
                self
            }
        }
    });
    let media_setter = chooses_media(op).then(|| {
        quote! {
            #[must_use]
            pub const fn media_type(mut self, value: MediaType) -> Self {
                self.media_type = value;
                self
            }
        }
    });
    quote! {
        #(#setters)*
        #body_setter
        #part_types_setter
        #media_setter
    }
}

/// Returns the type of the required body of `op` and its argument of `Params::new`, which accepts what converts into
/// a binary body.
pub(crate) fn new_body(space: &Space<'_>, op: &Operation) -> Option<(TokenStream, TokenStream)> {
    let b = op.body.as_ref().filter(|b| b.required)?;
    let t = body_ty(space, &b.contents, "Body");
    let arg = if matches!(&b.contents[..], [c] if blob(c)) { quote!(body: impl Into<#t>) } else { quote!(body: #t) };
    Some((t, arg))
}

/// Returns the arguments of `Params::new` in order: path parameters by their place in the URL, then every other
/// parameter that has neither `Option` nor a usable spec `default`.
pub(crate) fn new_args<'a>(space: &Space<'_>, op: &'a Operation) -> Vec<&'a Param> {
    let mut args: Vec<&Param> = op.params.iter().filter(|p| is_required_param(space, p)).collect();
    // A stable sort. Path parameters go by URL position and the rest in declaration order after them.
    args.sort_by_key(|p| {
        if p.location == Location::Path { op.path.find(&format!("{{{}}}", p.wire)).unwrap_or(0) } else { usize::MAX }
    });
    args
}

/// Can `Params::new` accept the path parameters and the body by position? Only when no two of them have one type,
/// aliases followed ([`Space::distinct`]): then a swap is a type error. A required value of a checked type is made with
/// its own `try_from` first. A body of several media types is an enum of its own, which no parameter has. A query or
/// header value always goes by name: a description that makes another one of its type required instead would keep a
/// positional call compiling with a new meaning. With a required query or header value there is only `builder`.
pub(crate) fn params_new_is_safe(space: &Space<'_>, op: &Operation) -> bool {
    let args = new_args(space, op);
    if args.iter().any(|p| p.location != Location::Path) {
        return false;
    }
    let mut types: Vec<&Ty> = args.iter().map(|p| &p.ty).collect();
    if let Some([one]) = op.body.as_ref().filter(|b| b.required).map(|b| b.contents.as_slice()) {
        types.push(&one.ty);
    }
    space.distinct(&types)
}

/// Returns `builders::Params`: each parameter by name through a typestate builder, with `Params::builder()`.
/// A client call accepts a builder that cannot fail once every required value is set. An operation without parameters
/// or body has none.
pub(crate) fn params_builder(space: &Space<'_>, op: &Operation) -> Option<TokenStream> {
    if op.params.is_empty() && op.body.is_none() {
        return None;
    }
    let member = |p: &Param| {
        Member::new(&p.name, ty(space, &p.ty, true), &p.wire)
            .required_option(p.ty.is_option())
            .unit(is_unit_ty(space, &p.ty))
    };
    let mut members: Vec<Member> = new_args(space, op).into_iter().map(member).collect();
    let body_member = |(t, unit): &(TokenStream, bool)| Member::new(&Name::new("body"), t.clone(), "body").unit(*unit);
    let body = op.body.as_ref().map(|b| match &b.contents[..] {
        [c] => (b.required, (content_ty(space, c), is_unit_ty(space, &c.ty))),
        _ => (b.required, (quote!(super::Body), false)),
    });
    if let Some((true, t)) = &body {
        members.push(body_member(t));
    }
    // A `const` has one value: the builder sets it and has no member for it.
    let mut fixed = TokenStream::new();
    for p in op.params.iter().filter(|p| !is_required_param(space, p)) {
        if is_const(space, &p.ty) {
            let (n, start) = (snake_ident(&p.name), param_start(space, p));
            fixed.extend(quote!(#n: #start,));
            continue;
        }
        members.push(if p.ty.is_option() {
            Member::new(&p.name, ty(space, p.ty.non_null(), true), &p.wire)
                .deprecated(p.deprecated)
                .unit(is_unit_ty(space, &p.ty))
                .option()
        } else {
            Member::new(&p.name, ty(space, &p.ty, true), &p.wire)
                .deprecated(p.deprecated)
                .unit(is_unit_ty(space, &p.ty))
                .optional(builder_start(space, p))
        });
    }
    if let Some((false, t)) = &body {
        members.push(body_member(t).option());
    }
    if chooses_part_types(op) {
        fixed.extend(quote!(part_types: ::honig::PartTypes::new(),));
    }
    if chooses_media(op) {
        fixed.extend(quote!(media_type: super::MediaType::ALL[0],));
    }
    // A body of several media types is `super::Body`, which needs no import.
    let single = op.body.iter().filter_map(|b| if let [c] = &b.contents[..] { Some(&c.ty) } else { None });
    let uses_types = op.params.iter().map(|p| &p.ty).chain(single).any(|t| mentions(t).0);
    let types_import = crate::emit::rust::http::shared::types_import(uses_types);
    let plain = plain_builder(space, op);
    let builder = Builder { name: ident("Params"), target: quote!(super::Params), outer: None, plain, members, fixed };
    let builder = builder.tokens();
    Some(quote! {
        pub mod builders {
            #types_import
            #builder
        }
    })
}

/// Returns whether `builders::Params` builds without parsing a value: then a set builder cannot fail.
fn plain_builder(space: &Space<'_>, op: &Operation) -> bool {
    let bodies = op.body.iter().flat_map(|b| &b.contents).map(|c| &c.ty);
    !op.params.iter().map(|p| &p.ty).chain(bodies).any(|t| parses(space, t))
}

/// Returns the client's `IntoArg` of a `builders::Params` whose required members are set, when it cannot fail.
pub(super) fn built_arg(space: &Space<'_>, op: &Operation) -> Option<TokenStream> {
    if (op.params.is_empty() && op.body.is_none()) || !plain_builder(space, op) {
        return None;
    }
    let body_ty = new_body(space, op).map(|(t, _)| t);
    let given = new_args(space, op).into_iter().map(|p| ty(space, &p.ty, true)).chain(body_ty);
    Some(quote!(::honig::built_arg!(#(#given),*);))
}

/// Returns whether `Params::new` can set the optional parameter `p` in a `const fn`? Yes for `None` or a spec default
/// that is a number, a boolean or a listed enum value. A string default is built at run time (`to_owned`).
fn const_default(space: &Space<'_>, p: &Param) -> bool {
    let Some(d) = &p.default else { return p.ty.is_option() };
    let Ty::Named(id) = p.ty.non_null() else {
        return matches!(p.ty.non_null(), Ty::Leaf(Leaf::Bool | Leaf::Int(_) | Leaf::F32 | Leaf::F64));
    };
    match &space.types.get(*id).kind {
        Kind::StrEnum(values) => values.iter().any(|v| d.as_str() == Some(v.wire.as_str())),
        // Validation leaves out a default that is not one of the values.
        Kind::IntEnum(_) => true,
        // A number default is the tuple of its literal. A string one is built at run time.
        Kind::Checked(c) => !matches!(c.base, Ty::Leaf(Leaf::String | Leaf::Decimal | Leaf::Decimal128)),
        Kind::Struct(_)
        | Kind::Alias(_)
        | Kind::Union(_)
        | Kind::Newtype(_)
        | Kind::JsonText(_)
        | Kind::Const(_)
        | Kind::Pending => false,
    }
}

/// Returns `NAME`, `METHOD` and `PATH` of `op`, for code that calls it and for the server, which builds its
/// `OperationSpec` of a path operation from them.
pub(super) fn op_consts(op: &Operation) -> TokenStream {
    let (name, method, path) = (lit(&snake(&op.name)), lit(op.method.as_str()), lit(&op.path));
    quote!(pub const NAME: &str = #name; pub const METHOD: &str = #method; pub const PATH: &str = #path;)
}

/// Returns `Params` with its `SERVERS`.
pub(crate) fn params_struct(space: &Space<'_>, op: &Operation, conveniences: bool) -> TokenStream {
    let servers = (!op.servers.is_empty()).then(|| {
        let urls = op.servers.iter().map(server_url);
        quote! {
            pub const SERVERS: &[::honig::ServerUrl] = &[#(#urls),*];
        }
    });
    let server_enum = (op.servers.len() > 1).then(|| {
        let names: Vec<_> =
            op.servers.iter().map(|s| pascal_ident(&Name::new(s.name.as_deref().unwrap_or_default()))).collect();
        let docs = op.servers.iter().map(|s| doc_opt(s.doc.as_deref()));
        let urls = op.servers.iter().map(server_url);
        quote! {
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum Server { #(#docs #names,)* }
            impl Server {
                #[must_use]
                pub const fn url(self) -> ::honig::ServerUrl {
                    match self { #(Self::#names => #urls,)* }
                }
            }
        }
    });
    let mut tys: Vec<&Ty> = op.params.iter().map(|p| &p.ty).collect();
    if let Some(body) = &op.body {
        tys.extend(body.contents.iter().map(|c| &c.ty));
    }
    let eq = eq_derive(space, &tys);
    let fields = op.params.iter().map(|p| {
        let doc = doc_opt(p.doc.as_deref());
        let dep = p.deprecated.then(|| quote!(#[deprecated]));
        let (name, t) = (snake_ident(&p.name), ty(space, &p.ty, true));
        quote!(#doc #dep pub #name: #t,)
    });
    let body_field = op.body.as_ref().map(|body| {
        let doc = doc_opt(with_media_doc(body.doc.clone(), &body.contents).as_deref());
        let t = body_ty(space, &body.contents, "Body");
        let t = if body.required { t } else { quote!(Option<#t>) };
        quote!(#doc pub body: #t,)
    });
    let part_types_field = part_types_field(op);
    let (media_field, media_enum) = (media_field(op), media_enum(op));
    let new = conveniences.then(|| params_new(space, op)).filter(|_| params_new_is_safe(space, op));
    let builder = conveniences.then(|| params_builder(space, op)).flatten();
    if op.params.is_empty() && op.body.is_none() && part_types_field.is_none() && media_field.is_none() {
        return quote!(#servers #server_enum);
    }
    quote! {
        #servers
        #server_enum
        #[derive(Debug, Clone, PartialEq, #eq)]
        pub struct Params {
            #(#fields)*
            #body_field
            #part_types_field
            #media_field
        }
        #media_enum
        #new
        #builder
    }
}
