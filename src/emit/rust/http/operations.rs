//! `operations.rs`: the parameters, responses, links and callbacks of each operation.

use honig::__private::{CLASS, FINAL};
use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::server::{operation_type, requirements_of, scheme_trait, variants};
use super::shared::{Boxing, VariantShape};
use super::shared::{
    blob, chooses_media, chooses_part_types, collapses, media_enum, media_field, media_init, param_start,
    part_types_field, part_types_init, resp_body_ty, status_enum, variant_codes,
};
use super::shared::{
    body_ty, boxed, boxing, content_ty, eq_derive, is_const, is_required_param, param_init, server_url, status_code,
    status_value, variant_shape,
};
use crate::emit::rust::builder::{Builder, Member, Start};
use crate::emit::rust::names::{off_prelude, pascal_with, snake};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{builder_setter, converts, is_unit_ty};
use crate::emit::rust::syntax::{doc_opt, ident, lit, mentions, ty};
use crate::emit::rust::syntax::{pascal_ident, snake_ident};
use crate::emit::rust::types::parses;
use crate::emit::rust::{Entry, ItemKind, Part};
use crate::ir::Api;
use crate::ir::http::{Content, Location, OpKind, Operation, Param, Resp, ResponseHeader, Status};
use crate::ir::media::MediaKind;
use crate::ir::names::Name;
use crate::ir::types::{Kind, Leaf, Ty};

mod links;
use links::{LinkInput, links_mod, template_source};

/// Returns whether `operations.rs` has the conveniences for code that calls the API: not in a binary without a client.
fn conveniences(opts: &crate::emit::Options) -> bool {
    !opts.rust.binary || opts.client.is_some()
}

/// Returns `operations.rs`. `conveniences`: `METHOD`, `PATH`, `Params::new` and the `tags` modules for code that calls
/// the API. A binary that only serves it (no client) never refers to them. So they are left out and not left unused.
/// In a binary an item that nothing refers to is dead code, and a handler may build only some of the responses of its
/// operation, or none when it is left to its `501` default.
pub(crate) fn operations(api: &Api, space: &Space<'_>, opts: &crate::emit::Options) -> Vec<Part> {
    let (binary, serves, conveniences) = (opts.rust.binary, opts.server.is_some(), conveniences(opts));
    let mods = api.http.operations.iter().map(|op| operation_mod(api, space, op, opts));
    let dead_code = match (binary, serves, conveniences) {
        (false, ..) => None,
        (true, true, _) => Some("a handler may build only some of the responses of its operation"),
        (true, false, true) => {
            Some("a binary calls part of the client: its `SERVERS`, `Params::new`, `METHOD` and `PATH` may go unused")
        }
        (true, false, false) => Some("without a client or a server a binary refers to none of the operations"),
    };
    let defaults = dead_code.map(|reason| quote!(#![allow(dead_code, reason = #reason)]));
    let header = quote!(#defaults);
    let tags = conveniences.then(|| tags_mod(api)).flatten();
    let responses = responses_mod(space, &api.http.operations);
    let security = super::security::Securities::new(api).consts();
    let scopes = super::security::scope_enums(api);
    let servers = conveniences.then(|| {
        let (doc, urls) = (servers_doc(api), api.servers.iter().map(server_url));
        quote! {
            #doc
            pub const SERVERS: &[::honig::ServerUrl] = &[#(#urls),*];
        }
    });
    let paths: Vec<&Operation> = api.http.operations.iter().filter(|o| super::shared::is_path(o)).collect();
    let all = [variants(&paths), crate::emit::rust::asyncapi::ws::channels::socket_variants(api)].concat();
    let operation = (!all.is_empty()).then(|| operation_type(&format_ident!("Operation"), &all));
    let hooks: Vec<&Operation> = api.http.operations.iter().filter(|o| !super::shared::is_path(o)).collect();
    let hook_operation =
        (!hooks.is_empty()).then(|| operation_type(&format_ident!("WebhookOperation"), &variants(&hooks)));
    // The scheme types of the server's `Api` traits, which `Security` refers to without referring to the server.
    let (served, checked) = (requirements_of(api, &paths, true), requirements_of(api, &hooks, false));
    let schemes = serves.then(|| scheme_trait(api, &served, "Schemes", "SchemeValue")).flatten();
    let hook_schemes = serves.then(|| scheme_trait(api, &checked, "WebhookSchemes", "WebhookSchemeValue")).flatten();
    // The XML root of a decoded body refers to `super::types` from inside the function of an operation module.
    let roots = opts.client.is_some()
        && api.http.operations.iter().filter(|op| super::client::has_codec(op)).any(|op| {
            op.responses.iter().flat_map(|r| &r.contents).any(|c| super::codec::xml_child(space, c).is_some())
        });
    let types = super::shared::types_import(roots);
    let mut parts = vec![(None, quote!(#header #types #servers #security))];
    parts.extend(scopes);
    parts.push((None, quote!(#operation #hook_operation #schemes #hook_schemes)));
    for (op, module) in api.http.operations.iter().zip(mods) {
        let name = snake_ident(&op.name).to_string();
        parts.push((Some(Entry { name, kind: ItemKind::Operation, pointer: Some(op.pointer.clone()) }), module));
    }
    parts.extend(handshake_mods(api, space, opts));
    parts.push((None, quote!(#responses)));
    if let Some(tags) = tags {
        parts.push((Some(Entry { name: "tags".to_owned(), kind: ItemKind::Tags, pointer: None }), tags));
    }
    parts
}

/// Returns the descriptions of the servers as a numbered list. The number is the index into `SERVERS`.
fn servers_doc(api: &Api) -> TokenStream {
    let text: Vec<String> = api
        .servers
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.doc.as_deref().map(|d| format!("{i}. {}", d.trim())))
        .collect();
    doc_opt(Some(&text.join("\n")))
}

/// Returns `pub mod responses`: the body of each `components/responses` entry with several media types. Each is
/// declared once. The `<Variant>Body` of an operation refers to it.
fn responses_mod(space: &Space<'_>, ops: &[Operation]) -> Option<TokenStream> {
    let mut seen = BTreeSet::new();
    let mut items = vec![];
    let mut uses_types = false;
    let mut shapes: Vec<(String, String)> = vec![];
    for op in ops {
        let bx = boxing(space, op);
        for (i, r) in op.responses.iter().enumerate() {
            let Some(shared) = r
                .shared
                .as_ref()
                .filter(|_| r.contents.len() > 1 && !collapses(space, r))
                .map(|s| off_prelude(s, "Response"))
            else {
                continue;
            };
            if !seen.insert(shared.clone()) {
                continue;
            }
            // A body like an earlier one (same media types and same types) is that type.
            let key = format!("{:?}", r.contents.iter().map(|c| (&c.media, &c.ty)).collect::<Vec<_>>());
            if let Some((_, first)) = shapes.iter().find(|(k, _)| *k == key) {
                let (name, first) = (format_ident!("{shared}"), format_ident!("{first}"));
                items.push(quote!(pub type #name = #first;));
                continue;
            }
            shapes.push((key, shared.clone()));
            uses_types |= r.contents.iter().any(|c| mentions(&c.ty).0);
            items.push(content_enum(space, &shared, &r.contents, &bx.resp_enums[i]));
        }
    }
    let types_import = crate::emit::rust::syntax::nested_types_import(uses_types);
    (!items.is_empty()).then(|| {
        quote! {
            pub mod responses {
                #types_import
                #(#items)*
            }
        }
    })
}

/// Tags nested under parents deeper than this are left out: a `parent` chain may loop.
const MAX_TAG_DEPTH: usize = 16;

/// Returns `pub mod tags`: one module per tag re-exporting its operations' modules,
/// nested under its 3.2 `parent`. Operations stay reachable at the top level.
pub(crate) fn tags_mod(api: &Api) -> Option<TokenStream> {
    // A tag shows when it or a descendant has operations.
    fn shown(api: &Api, name: &str, used: &dyn Fn(&str) -> bool, depth: usize) -> bool {
        depth < MAX_TAG_DEPTH
            && (used(name)
                || api.tags.iter().any(|c| c.parent.as_deref() == Some(name) && shown(api, &c.name, used, depth + 1)))
    }
    fn module(
        api: &Api,
        tag: &crate::ir::Tag,
        used: &dyn Fn(&str) -> bool,
        depth: usize,
        taken: &mut BTreeSet<String>,
    ) -> TokenStream {
        let name = snake_ident(&crate::ir::names::unique(Name::new(&tag.name), taken));
        let doc = doc_opt(tag.doc.as_deref());
        let up = (0..depth + 2).map(|_| quote!(super));
        let ops: Vec<_> =
            api.http.operations.iter().filter(|o| o.tags.contains(&tag.name)).map(|o| snake_ident(&o.name)).collect();
        let reexport = (!ops.is_empty()).then(|| quote!(pub use #(#up)::*::{#(#ops),*};));
        // No module takes the name of the module that contains it.
        let mut inner = crate::ir::names::reserved(&[tag.name.as_str()]);
        let children = api
            .tags
            .iter()
            .filter(|c| c.parent.as_deref() == Some(tag.name.as_str()) && shown(api, &c.name, used, depth + 1))
            .map(|c| module(api, c, used, depth + 1, &mut inner));
        quote! { #doc pub mod #name { #reexport #(#children)* } }
    }
    let used = |t: &str| api.http.operations.iter().any(|o| o.tags.iter().any(|x| x == t));
    let mut taken = crate::ir::names::reserved(&["tags"]);
    let roots: Vec<_> = api
        .tags
        .iter()
        .filter(|t| {
            t.parent.as_ref().is_none_or(|p| !api.tags.iter().any(|x| &x.name == p)) && shown(api, &t.name, &used, 0)
        })
        .map(|t| module(api, t, &used, 0, &mut taken))
        .collect();
    (!roots.is_empty()).then(|| {
        quote! {
            pub mod tags { #(#roots)* }
        }
    })
}

/// Returns `pub mod <operation>` with constants, `Params`, `Response` and body enums.
pub(crate) fn operation_mod(api: &Api, space: &Space<'_>, op: &Operation, opts: &crate::emit::Options) -> TokenStream {
    let (conveniences, serves, client) = (conveniences(opts), opts.server.is_some(), opts.client.is_some());
    let bx = boxing(space, op);
    let codec = client.then(|| super::client::client_codec(space, api, op)).flatten();
    let server_codec = serves.then(|| super::server::server_codec(space, api, op));
    let consts = (conveniences || serves).then(|| op_consts(op));
    let mut items = vec![quote!(#consts), params_struct(space, op, conveniences)];
    if let Some(body) = &op.body
        && body.contents.len() > 1
    {
        items.push(content_enum(space, "Body", &body.contents, &bx.body_enum));
    }
    response_enum(&mut items, api, space, op, &bx);
    items.extend(serves.then(|| super::server::security_enum(api, op)).flatten());
    items.extend(serves.then(|| super::server::request_alias(op)));
    // A client call accepts the one value of `Params::new` or a set builder.
    if client {
        items.extend(one_value_arg(space, op));
        items.extend(built_arg(space, op));
    }
    items.extend(links_mod(api, space, op));
    items.extend(callbacks_mod(api, op));
    // Imports follow from the types used and not from a scan of the text.
    let all_tys =
        op.params.iter().map(|p| &p.ty).chain(op.body.iter().flat_map(|b| b.contents.iter().map(|c| &c.ty))).chain(
            // A shared response's body is typed in `responses`; its headers stay here.
            op.responses.iter().flat_map(|r| {
                let own = r.shared.is_none() || r.contents.len() < 2 || collapses(space, r);
                r.contents.iter().filter(move |_| own).map(|c| &c.ty).chain(r.headers.iter().map(|h| &h.ty))
            }),
        );
    let uses_types = all_tys.map(mentions).any(|(named, _)| named);
    // `decode_response` decodes the bodies of shared responses too.
    let decodes_types = codec.is_some()
        && !super::client::only_sequence(op)
        && op.responses.iter().flat_map(|r| &r.contents).any(|c| mentions(&c.ty).0);
    let types_import = crate::emit::rust::syntax::nested_types_import(uses_types || decodes_types);
    let doc = doc_opt(op.doc.as_deref());
    let name = snake_ident(&op.name);
    quote! {
        #doc
        pub mod #name {
            #types_import
            #(#items)*
            #codec
            #server_codec
        }
    }
}

/// Returns `IntoArg` of the one required value of `op`, so that its client call accepts the value itself, and of each
/// branch of a union body. `None` when `Params::new` takes no value or several.
fn one_value_arg(space: &Space<'_>, op: &Operation) -> Option<TokenStream> {
    let args = new_args(space, op);
    let body = op.body.as_ref().filter(|b| b.required);
    let (t, branches) = match (args.as_slice(), body) {
        ([p], None) => (p.rust_ty(space), vec![]),
        ([], Some(b)) => {
            let branches = match &b.contents[..] {
                // A sequence is `Items`, which a `Vec` of its items converts into.
                [c] if c.streams() && matches!(c.ty, Ty::Vec(_)) => vec![ty(space, &c.ty, true)],
                [c] => crate::emit::rust::types::access::branch_types(space, &c.ty),
                _ => vec![],
            };
            (body_ty(space, &b.contents, "Body"), branches)
        }
        _ => return None,
    };
    params_new_is_safe(space, op).then(|| quote!(::honig::value_arg!(#t; #(#branches),*);))
}

/// Returns `pub mod callbacks`: per callback of `op` a function that evaluates its URL
/// expression (`{$request.body#/callbackUrl}`) against the request that `op`
/// received. Pass the result to the `WebhookClient` method that sends it.
pub(crate) fn callbacks_mod(api: &Api, op: &Operation) -> Option<TokenStream> {
    let mut seen = BTreeSet::new();
    let mut taken = BTreeSet::new();
    let mut fns = vec![];
    for cb in &api.http.operations {
        let OpKind::Callback { parent, name, expression } = &cb.kind else { continue };
        if *parent != op.name || !seen.insert((name.clone(), expression.clone())) {
            continue;
        }
        let f = format_ident!("{}", snake(&crate::ir::names::unique(Name::new(&format!("{name}_url")), &mut taken)));
        let (src, inputs) = template_source(op, expression, None);
        let request = ident(if inputs.contains(&LinkInput::Request) { "request" } else { "_request" });
        // The exchange only when the expression reads more than the parameters: the response or the URL.
        let exchange = inputs.contains(&LinkInput::Exchange).then(|| quote!(, exchange: &::honig::Exchange<'_>));
        // A URL with no runtime expression is the text itself.
        let url = if inputs.contains(&LinkInput::Constant) {
            let text = lit(expression);
            quote!(Some(#text.to_owned()))
        } else {
            quote!(#src.map(::honig::__private::value_text))
        };
        fns.push(quote! {
            #[must_use]
            pub fn #f(#request: &super::Params #exchange) -> Option<String> {
                #url
            }
        });
    }
    (!fns.is_empty()).then(|| {
        quote! {
            pub mod callbacks {
                #(#fns)*
            }
        }
    })
}

/// Returns the module of each socket's handshake: its `Params` as those of an operation, what a client call accepts
/// for them and, when serving, the items of [`handshake_items`](super::server::handshake_items).
fn handshake_mods(api: &Api, space: &Space<'_>, opts: &crate::emit::Options) -> Vec<Part> {
    let (conveniences, serves, client) = (conveniences(opts), opts.server.is_some(), opts.client.is_some());
    let sockets = api.messaging.sockets.iter();
    let with_ops = sockets.filter_map(|s| Some((s, crate::emit::rust::asyncapi::ws::channels::handshake(api, s)?)));
    with_ops
        .map(|(channel, op)| {
            let mut items = vec![params_struct(space, op, conveniences)];
            if client {
                items.extend(one_value_arg(space, op));
                items.extend(built_arg(space, op));
            }
            let imports_types = op.params.iter().any(|p| mentions(&p.ty).0);
            items.extend(serves.then(|| super::server::handshake_items(api, space, channel, op, imports_types)));
            let types = crate::emit::rust::syntax::nested_types_import(imports_types);
            let (module, doc) = (snake_ident(&op.name), format!(" The handshake of a connection to `{}`.", op.path));
            let item = quote! {
                #[doc = #doc]
                pub mod #module {
                    #types
                    #(#items)*
                }
            };
            let entry =
                Entry { name: module.to_string(), kind: ItemKind::Operation, pointer: Some(channel.pointer.clone()) };
            (Some(entry), item)
        })
        .collect()
}

/// A value that generated code passes by its field name: a parameter or a response header.
trait Field {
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
    match (super::shared::set_cookie(space, h), &h.ty) {
        (false, t) => ty(space, t, true),
        (true, Ty::Option(_)) => quote!(Option<::honig::SetCookie>),
        (true, _) => quote!(::honig::SetCookie),
    }
}

/// Returns `name: T` of `field`.
fn typed_arg(space: &Space<'_>, field: &impl Field) -> TokenStream {
    let (n, t) = (snake_ident(field.name()), field.rust_ty(space));
    quote!(#n: #t)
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
            pub const fn media(mut self, value: Media) -> Self {
                self.media = value;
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
                .optional(Start::Value(param_start(space, p)))
        });
    }
    if let Some((false, t)) = &body {
        members.push(body_member(t).option());
    }
    if chooses_part_types(op) {
        fixed.extend(quote!(part_types: ::honig::PartTypes::new(),));
    }
    if chooses_media(op) {
        fixed.extend(quote!(media: super::Media::ALL[0],));
    }
    // A body of several media types is `super::Body`, which needs no import.
    let single = op.body.iter().filter_map(|b| if let [c] = &b.contents[..] { Some(&c.ty) } else { None });
    let uses_types = op.params.iter().map(|p| &p.ty).chain(single).any(|t| mentions(t).0);
    let types_import = super::shared::types_import(uses_types);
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
fn built_arg(space: &Space<'_>, op: &Operation) -> Option<TokenStream> {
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
fn op_consts(op: &Operation) -> TokenStream {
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

/// Returns `doc` and then the description of the only media type of a body. With several
/// each content enum variant carries its own.
pub(crate) fn with_media_doc(doc: Option<String>, contents: &[Content]) -> Option<String> {
    let [c] = contents else { return doc };
    let Some(media) = c.doc.as_deref().map(str::trim).filter(|d| !d.is_empty()) else { return doc };
    Some(match doc {
        Some(d) => format!("{d}\n\n{media}"),
        None => media.to_owned(),
    })
}

/// Returns `Eq,` when no body or header of `responses` contains a float.
fn responses_eq<'r>(space: &Space<'_>, responses: impl Iterator<Item = &'r Resp>) -> Option<TokenStream> {
    let tys: Vec<&Ty> =
        responses.flat_map(|r| r.contents.iter().map(|c| &c.ty).chain(r.headers.iter().map(|h| &h.ty))).collect();
    eq_derive(space, &tys)
}

/// Emits the `Response` enum of one operation and its per-status content enums.
pub(crate) fn response_enum(items: &mut Vec<TokenStream>, api: &Api, space: &Space<'_>, op: &Operation, bx: &Boxing) {
    responses(items, space, op, bx);
    for r in op.responses.iter().filter(|r| status_code(r).is_none()) {
        let name = status_enum(r);
        let codes = variant_codes(op, r);
        if let Some(shared) = shared_status_enum(api, r, &codes) {
            items.push(shared);
            continue;
        }
        items.push(status_set(op, r, &name));
    }
    for (i, r) in op.responses.iter().enumerate() {
        if r.contents.len() < 2 || collapses(space, r) {
            continue;
        }
        let name = format_ident!("{}", pascal_with(&r.variant, "Body"));
        if let Some(shared) = &r.shared {
            // The body of the response is declared once in `responses`.
            let shared = format_ident!("{}", off_prelude(shared, "Response"));
            items.push(quote!(pub type #name = super::responses::#shared;));
            continue;
        }
        items.push(content_enum(space, &name.to_string(), &r.contents, &bx.resp_enums[i]));
    }
}

/// Emits `Response` with its `Display`: with `ErrorResponse` and `into_result` when `op` declares a success and a
/// failure, with `into_result` and an uninhabited `ErrorResponse` when it declares no failure.
fn responses(items: &mut Vec<TokenStream>, space: &Space<'_>, op: &Operation, bx: &Boxing) {
    let eq = responses_eq(space, op.responses.iter());
    let variant = |numbered| response_variant(space, bx, numbered);
    let (successes, failures): (Vec<Numbered<'_>>, Vec<Numbered<'_>>) =
        op.responses.iter().enumerate().partition(|(_, r)| r.is_success());
    let into_result = into_result(space, &successes, &failures, bx);
    let (success, item) = into_result.unzip();
    items.extend(item.flatten());
    let constructors = constructors(space, op, bx);
    let variants = op.responses.iter().enumerate().map(variant);
    items.push(quote! {
        #[derive(Debug, Clone, PartialEq, #eq)]
        pub enum Response {
            #(#variants)*
        }
    });
    items.push(display(&quote!(Response), op.responses.iter()));
    if !successes.is_empty() && !failures.is_empty() {
        let failure_eq = responses_eq(space, failures.iter().map(|(_, r)| *r));
        let errs = failures.iter().copied().map(variant);
        items.push(quote! {
            #[derive(Debug, Clone, PartialEq, #failure_eq)]
            pub enum ErrorResponse {
                #(#errs)*
            }
        });
        items.push(display(&quote!(ErrorResponse), failures.iter().map(|(_, r)| *r)));
        items.push(error_status(failures.iter().map(|(_, r)| *r)));
    } else if success.is_some() {
        items.push(quote!(
            pub type ErrorResponse = std::convert::Infallible;
        ));
    }
    if success.is_some() || !constructors.is_empty() {
        items.push(quote!(impl Response { #success #(#constructors)* }));
    }
}

/// Returns `Display` and `Error` of the enum `name` of `responses`: `status 404 (NotFound)`, then the body when the
/// text [`shows_body`].
fn display<'r>(name: &TokenStream, responses: impl Iterator<Item = &'r Resp>) -> TokenStream {
    let arms = responses.map(|r| {
        let v = pascal_ident(&r.variant);
        let shown = shows_body(r);
        let (code, arg) = match status_code(r) {
            Some(c) => (c.to_string(), None),
            None => ("{}".to_owned(), Some(quote!(status.as_u16()))),
        };
        let body = shown.then(|| quote!(::honig::__private::JsonText(body)));
        let text = lit(&format!("status {code} ({v}){}", if shown { ": {}" } else { "" }));
        let pat = match (variant_shape(r), arg.is_some(), shown) {
            (VariantShape::Unit, ..) => quote!(Self::#v),
            (VariantShape::Tuple, _, true) => quote!(Self::#v(body)),
            (VariantShape::Tuple, _, false) => quote!(Self::#v(..)),
            (VariantShape::Struct, true, true) => quote!(Self::#v { status, body, .. }),
            (VariantShape::Struct, true, false) => quote!(Self::#v { status, .. }),
            (VariantShape::Struct, false, true) => quote!(Self::#v { body, .. }),
            (VariantShape::Struct, false, false) => quote!(Self::#v { .. }),
        };
        if arg.is_none() && body.is_none() {
            return quote!(#pat => f.write_str(#text),);
        }
        let args = arg.iter().chain(&body);
        quote!(#pat => write!(f, #text, #(#args),*),)
    });
    quote! {
        impl std::fmt::Display for #name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    #(#arms)*
                }
            }
        }
        impl std::error::Error for #name {}
    }
}

/// Returns `ErrorResponse::status` and the `ClientError` that a failure becomes.
fn error_status<'r>(failures: impl Iterator<Item = &'r Resp>) -> TokenStream {
    let arms = failures.map(|r| {
        let v = pascal_ident(&r.variant);
        match status_code(r) {
            Some(c) => {
                let (code, pat) = (status_value(c), any_of(r));
                quote!(#pat => #code,)
            }
            None => quote!(Self::#v { status, .. } => status.status_code(),),
        }
    });
    quote! {
        impl ErrorResponse {
            #[must_use]
            pub fn status(&self) -> ::honig::http::StatusCode {
                match self {
                    #(#arms)*
                }
            }
        }
        impl From<ErrorResponse> for ::honig::ClientError {
            fn from(e: ErrorResponse) -> Self {
                Self::ErrorResponse { status: e.status(), response: Box::new(e) }
            }
        }
    }
}

/// Returns the variant of response `r` with its doc.
fn response_variant(space: &Space<'_>, bx: &Boxing, (i, r): Numbered<'_>) -> TokenStream {
    let doc = doc_opt(with_media_doc(r.doc.clone(), &r.contents).as_deref());
    let v = pascal_ident(&r.variant);
    let body = || boxed(bx.resp[i], resp_body_ty(space, r, &pascal_with(&r.variant, "Body")));
    match variant_shape(r) {
        VariantShape::Unit => quote!(#doc #v,),
        VariantShape::Tuple => {
            let t = body();
            quote!(#doc #v(#t),)
        }
        VariantShape::Struct => {
            let status = status_code(r).is_none().then(|| {
                let e = status_enum(r);
                quote!(status: #e,)
            });
            let body_field = (!r.contents.is_empty()).then(|| {
                let t = body();
                quote!(body: #t,)
            });
            let headers = r.headers.iter().map(|h| {
                let (arg, d) = (typed_arg(space, h), doc_opt(h.doc.as_deref()));
                let dep = h.deprecated.then(|| quote!(#[deprecated]));
                quote!(#d #dep #arg,)
            });
            quote!(#doc #v { #status #body_field #(#headers)* },)
        }
    }
}

/// Returns the status of range or `default` response `r`, `name`: a [`honig::Undeclared`] of its class without the
/// codes and classes that the other responses of `op` declare.
fn status_set(op: &Operation, r: &Resp, name: &proc_macro2::Ident) -> TokenStream {
    let set = format_ident!("{name}Set");
    let class = match r.status {
        Status::Range(n) => {
            let n = proc_macro2::Literal::u16_unsuffixed(n);
            Some(quote!(const CLASS: Option<u16> = Some(#n);))
        }
        Status::Code(_) | Status::Default => None,
    };
    let in_set = |c: u16| match r.status {
        Status::Range(n) => c / CLASS == n,
        Status::Code(_) | Status::Default => FINAL.contains(&c),
    };
    let declared =
        (op.responses.iter()).filter_map(status_code).filter(|c| in_set(*c)).map(proc_macro2::Literal::u16_unsuffixed);
    let classes: Vec<proc_macro2::Literal> = (op.responses.iter())
        .filter(|_| r.status == Status::Default)
        .filter_map(
            |x| if let Status::Range(n) = x.status { Some(proc_macro2::Literal::u16_unsuffixed(n)) } else { None },
        )
        .collect();
    let classes = (!classes.is_empty()).then(|| quote!(const DECLARED_CLASSES: &'static [u16] = &[#(#classes),*];));
    quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct #set;
        impl ::honig::__private::StatusSet for #set {
            #class
            const DECLARED: &'static [u16] = &[#(#declared),*];
            #classes
        }
        pub type #name = ::honig::Undeclared<#set>;
    }
}

/// Returns the re-export of the status enum of an earlier range or `default` response with the same `codes`, `None`
/// when `r` is the first.
fn shared_status_enum(api: &Api, r: &Resp, codes: &[u16]) -> Option<TokenStream> {
    // The operation with the first name defines it, whatever the order of the description.
    let (owner, first) = (api.http.operations.iter())
        .flat_map(|o| o.responses.iter().filter(|x| status_code(x).is_none()).map(move |x| (o, x)))
        .filter(|(o, x)| variant_codes(o, x) == codes)
        .min_by(|(a, _), (b, _)| a.name.cmp(&b.name))?;
    if std::ptr::eq(first, r) {
        return None;
    }
    let (module, defined, name) = (snake_ident(&owner.name), status_enum(first), status_enum(r));
    Some(if defined == name {
        quote!(pub use super::#module::#name;)
    } else {
        quote!(pub use super::#module::#defined as #name;)
    })
}

/// Returns a constructor of `Response` per variant that carries anything: `Response::ok(body)`. It takes every value of
/// the variant in order: the status of a range, the body, then each header, an optional one as an `Option`, so leaving
/// one out is a `None` that the caller writes. A boxed body is boxed here. A variant with two values of one type, aliases
/// followed, gets none: a reorder of its headers in the description would swap them ([`Space::distinct`]).
fn constructors(space: &Space<'_>, op: &Operation, bx: &Boxing) -> Vec<TokenStream> {
    (op.responses.iter().enumerate())
        .filter(|(_, r)| variant_shape(r) != VariantShape::Unit)
        .filter(|(_, r)| {
            // The status has an enum of its own and a body of several media types too: neither can swap.
            let body = if let [one] = r.contents.as_slice() { Some(&one.ty) } else { None };
            space.distinct(&body.into_iter().chain(r.headers.iter().map(|h| &h.ty)).collect::<Vec<_>>())
        })
        .map(|(i, r)| {
            let (v, name) = (pascal_ident(&r.variant), snake_ident(&r.variant));
            let body_ty = resp_body_ty(space, r, &pascal_with(&r.variant, "Body"));
            let body = if bx.resp[i] { quote!(Box::new(body)) } else { quote!(body) };
            let has_body = !r.contents.is_empty();
            let status = status_code(r).is_none().then(|| status_enum(r));
            let mut args: Vec<TokenStream> = status.iter().map(|s| quote!(status: #s)).collect();
            args.extend(has_body.then(|| quote!(body: #body_ty)));
            args.extend(r.headers.iter().map(|h| typed_arg(space, h)));
            let value = if variant_shape(r) == VariantShape::Tuple {
                quote!(Self::#v(#body))
            } else {
                let status = status.is_some().then(|| quote!(status,));
                let body = has_body.then(|| if bx.resp[i] { quote!(body: #body,) } else { quote!(body,) });
                let headers = r.headers.iter().map(|h| snake_ident(&h.name));
                quote!(Self::#v { #status #body #(#headers,)* })
            };
            let many = crate::emit::rust::syntax::many_arguments(args.len(), "one argument per value of the response");
            let deprecated = (r.headers.iter().any(|h| h.deprecated)).then(
                || quote!(#![allow(deprecated, reason = "a deprecated header is still a field of the response")]),
            );
            let constness = (!bx.resp[i]).then(|| quote!(const));
            quote! {
                #[must_use]
                pub #constness fn #name(#(#args),*) -> Self {
                    #many
                    #deprecated
                    #value
                }
            }
        })
        .collect()
}

/// Returns the pattern that matches the variant of `r` whatever it contains.
fn any_of(r: &Resp) -> TokenStream {
    let variant = pascal_ident(&r.variant);
    match variant_shape(r) {
        VariantShape::Unit => quote!(Self::#variant),
        VariantShape::Tuple => quote!(Self::#variant(..)),
        VariantShape::Struct => quote!(Self::#variant { .. }),
    }
}

/// Returns one pattern that matches any of `patterns`: in parentheses when there are several, as `@` needs.
fn or_pattern(patterns: &[TokenStream]) -> TokenStream {
    if let [one] = patterns { one.clone() } else { quote!((#(#patterns)|*)) }
}

/// Does the text of `r` as an error end with its body: one media type that decodes from text.
fn shows_body(r: &Resp) -> bool {
    let [c] = r.contents.as_slice() else { return false };
    matches!(c.kind, MediaKind::Json | MediaKind::Text | MediaKind::Xml | MediaKind::Form)
}

/// A response of an operation and its index among the responses.
type Numbered<'a> = (usize, &'a Resp);

/// Returns `into_result` with the arms of the `successes`, and the `Success` it returns: `None` without a success.
/// Each failure gets an arm that returns it in `ErrorResponse`. One success gives what it carries: nothing,
/// its body, its one header, or `Success` with a field for each. Several successes, or the `2XX` range, give the
/// response itself.
fn into_result(
    space: &Space<'_>,
    successes: &[Numbered<'_>],
    failures: &[Numbered<'_>],
    bx: &Boxing,
) -> Option<(TokenStream, Option<TokenStream>)> {
    let infallible = failures.is_empty();
    let (success, arm, item) = match successes {
        [] => return None,
        [(index, resp)] if status_code(resp).is_some() => one_success(space, resp, bx.resp[*index]),
        _ => {
            let patterns = or_pattern(&successes.iter().map(|(_, r)| any_of(r)).collect::<Vec<_>>());
            (quote!(Self), quote!(success @ #patterns => Ok(success),), None)
        }
    };
    let failed = failures.iter().map(|(_, r)| {
        let v = pascal_ident(&r.variant);
        match variant_shape(r) {
            VariantShape::Unit => quote!(Self::#v => Err(ErrorResponse::#v),),
            VariantShape::Tuple => quote!(Self::#v(body) => Err(ErrorResponse::#v(body)),),
            VariantShape::Struct => {
                let status = status_code(r).is_none().then(|| format_ident!("status"));
                let body = (!r.contents.is_empty()).then(|| format_ident!("body"));
                let fields: Vec<proc_macro2::Ident> =
                    status.into_iter().chain(body).chain(r.headers.iter().map(|h| snake_ident(&h.name))).collect();
                quote!(Self::#v { #(#fields),* } => Err(ErrorResponse::#v { #(#fields),* }),)
            }
        }
    });
    // A `Result` whose `Err` is uninhabited is no `#[must_use]` type for clippy.
    let must_use = infallible.then(|| quote!(#[must_use]));
    let method = quote! {
        #must_use
        pub fn into_result(self) -> Result<#success, ErrorResponse> {
            match self { #arm #(#failed)* }
        }
    };
    Some((method, item))
}

/// Returns the type that the one success `resp` gives from `into_result`, the match arm that destructures it and the item
/// that `Success` is: nothing, its body, its one header, or a struct `Success` with a field for its body and each header.
/// Fields keep their names when the description adds or reorders headers.
fn one_success(space: &Space<'_>, resp: &Resp, boxed_body: bool) -> (TokenStream, TokenStream, Option<TokenStream>) {
    let variant = pascal_ident(&resp.variant);
    let body = || {
        let name = pascal_with(&resp.variant, "Body");
        boxed(boxed_body, resp_body_ty(space, resp, &name))
    };
    match variant_shape(resp) {
        VariantShape::Unit => (quote!(()), quote!(Self::#variant => Ok(()),), None),
        VariantShape::Tuple => (body(), quote!(Self::#variant(body) => Ok(body),), None),
        VariantShape::Struct => {
            let mut names = vec![];
            let mut types = vec![];
            if !resp.contents.is_empty() {
                names.push(format_ident!("body"));
                types.push(body());
            }
            for header in &resp.headers {
                names.push(snake_ident(&header.name));
                types.push(header_ty(space, header));
            }
            if let ([name], [single]) = (&names[..], &types[..]) {
                return (single.clone(), quote!(Self::#variant { #name, .. } => Ok(#name),), None);
            }
            let tys: Vec<&Ty> = resp.contents.iter().map(|c| &c.ty).chain(resp.headers.iter().map(|h| &h.ty)).collect();
            let eq = eq_derive(space, &tys);
            let item = quote! {
                #[derive(Debug, Clone, PartialEq, #eq)]
                pub struct Success { #(pub #names: #types),* }
            };
            (quote!(Success), quote!(Self::#variant { #(#names),* } => Ok(Success { #(#names),* }),), Some(item))
        }
    }
}

/// Returns the enum `name` of a body or a response that has several media types: one variant per media type, boxed
/// where `plan` says so.
pub(crate) fn content_enum(space: &Space<'_>, name: &str, contents: &[Content], plan: &[bool]) -> TokenStream {
    let tys: Vec<&Ty> = contents.iter().map(|c| &c.ty).collect();
    let eq = eq_derive(space, &tys);
    let n = ident(name);
    let variants = contents.iter().zip(plan).map(|(c, b)| {
        let d = doc_opt(c.doc.as_deref());
        let (v, t) = (pascal_ident(&c.variant), boxed(*b, content_ty(space, c)));
        quote!(#d #v(#t),)
    });
    quote! {
        #[derive(Debug, Clone, PartialEq, #eq)]
        pub enum #n { #(#variants)* }
    }
}

#[cfg(test)]
mod tests;
