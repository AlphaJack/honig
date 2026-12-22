//! `operations.rs`: the parameters, responses, links and callbacks of each operation.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::server::{operation_type, requirements_of, scheme_trait, variants};

use super::shared::{body_ty, boxing, collapses, server_url};

use crate::emit::rust::names::{off_prelude, snake};
use crate::emit::rust::space::Space;

use crate::emit::rust::syntax::{doc_opt, ident, lit, mentions, snake_ident, ty};

use crate::emit::rust::{Entry, ItemKind, Part};
use crate::ir::Api;
use crate::ir::http::{OpKind, Operation};

use crate::ir::names::Name;
use crate::ir::types::Ty;

mod fields;
mod links;
mod params;
mod responses;
use fields::Field;
use links::{LinkInput, links_mod, template_source};
#[cfg(feature = "scaffold")]
pub(crate) use params::new_body;
use params::{built_arg, op_consts, params_struct};
pub(crate) use params::{new_args, params_new_is_safe};
use responses::{StatusSets, content_enum, response_enum};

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
    let sets = StatusSets::new(api);
    let mods = api.http.operations.iter().map(|op| operation_mod(api, space, &sets, op, opts));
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
pub(crate) fn operation_mod(
    api: &Api,
    space: &Space<'_>,
    sets: &StatusSets<'_>,
    op: &Operation,
    opts: &crate::emit::Options,
) -> TokenStream {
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
    response_enum(&mut items, sets, space, op, &bx);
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
            let (module, doc) = (snake_ident(&op.name), doc_opt(op.doc.as_deref()));
            let item = quote! {
                #doc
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

#[cfg(test)]
mod tests;
