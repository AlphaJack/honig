//! `operations.rs`: the parameters, responses, links and callbacks of each operation.

use honig::__private::{CLASS, FINAL};
use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::shared::{Boxing, VariantShape};
use super::shared::{
    blob, chooses_media, chooses_part_types, collapses, media_enum, media_field, media_init, param_start,
    part_types_field, part_types_init, resp_body_ty, status_enum, variant_codes,
};
use super::shared::{
    body_ty, boxed, boxing, content_ty, eq_derive, param_init, server_url, spec_default, status_code, variant_shape,
};
use crate::emit::rust::names::{off_prelude, pascal, pascal_with, snake};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{Member, builder_setter, converts};
use crate::emit::rust::syntax::{doc_opt, ident, json_tokens, lit, mentions, ty};
use crate::emit::rust::syntax::{pascal_ident, snake_ident};
use crate::emit::rust::types::parses;
use crate::ir::Api;
use crate::ir::http::{Content, Link, LinkTarget, Location, OpKind, Operation, Param, Resp, ResponseHeader, Status};
use crate::ir::media::MediaKind;
use crate::ir::names::Name;
use crate::ir::types::{Kind, Leaf, Ty};

/// Returns `operations.rs`. `conveniences`: `METHOD`, `PATH`, `Params::new` and the `tags` modules for code that calls
/// the API. A binary that only serves it (no client) never refers to them. So they are left out and not left unused.
/// In a binary an item that nothing refers to is dead code, and a handler may build only some of the responses of its
/// operation, or none when it is left to its `501` default.
pub(crate) fn operations(api: &Api, space: &Space<'_>, opts: &crate::emit::Options) -> TokenStream {
    let (binary, serves) = (opts.rust.binary, opts.server);
    let conveniences = !binary || opts.client;
    let mods = api.http.operations.iter().map(|op| operation_mod(api, space, op, conveniences, serves, opts.client));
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
    let operation = (!paths.is_empty()).then(|| super::server::operation_type(&format_ident!("Operation"), &paths));
    let hooks: Vec<&Operation> = api.http.operations.iter().filter(|o| !super::shared::is_path(o)).collect();
    let hook_operation =
        (!hooks.is_empty()).then(|| super::server::operation_type(&format_ident!("WebhookOperation"), &hooks));
    // The XML root of a decoded body refers to `super::types` from inside the function of an operation module.
    let roots = opts.client
        && api.http.operations.iter().filter(|op| super::client::has_codec(op)).any(|op| {
            op.responses.iter().flat_map(|r| &r.contents).any(|c| super::codec::xml_child(space, c).is_some())
        });
    let types = super::shared::types_import(roots);
    quote! { #header #types #servers #security #scopes #operation #hook_operation #(#mods)* #responses #tags }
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
            .filter(|c| {
                c.parent.as_deref() == Some(tag.name.as_str())
                    && depth < MAX_TAG_DEPTH
                    && shown(api, &c.name, used, depth + 1)
            })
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
    op: &Operation,
    conveniences: bool,
    serves: bool,
    client: bool,
) -> TokenStream {
    let bx = boxing(space, op);
    let codec = client.then(|| super::client::client_codec(space, api, op)).flatten();
    let server_codec = serves.then(|| super::server::server_codec(space, api, op));
    let params = params_struct(space, op, conveniences, serves);
    let mut items = vec![params];
    if let Some(body) = &op.body
        && body.contents.len() > 1
    {
        items.push(content_enum(space, "Body", &body.contents, &bx.body_enum));
    }
    response_enum(&mut items, api, space, op, &bx);
    items.extend(serves.then(|| super::server::security_enum(api, op)).flatten());
    items.extend(serves.then(|| super::server::request_alias(op)));
    items.extend((client && conveniences).then(|| one_value_arg(space, op)).flatten());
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
    let (uses_types, _) = all_tys.map(mentions).fold((false, false), |a, b| (a.0 || b.0, a.1 || b.1));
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
                [c] if !blob(c) => crate::emit::rust::types::access::branch_types(space, &c.ty),
                _ => vec![],
            };
            (body_ty(space, &b.contents, "Body"), branches)
        }
        _ => return None,
    };
    params_new_is_safe(space, op).then(|| quote!(::honig::value_arg!(#t; #(#branches),*);))
}

/// Returns the operation a link points at.
pub(crate) fn link_target<'a>(api: &'a Api, target: &LinkTarget) -> Option<&'a Operation> {
    api.http.operations.iter().find(|o| match target {
        LinkTarget::Id(id) => o.operation_id.as_deref() == Some(id.as_str()),
        LinkTarget::Pointer(p) => &o.pointer == p,
    })
}

/// Which input a link value uses.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LinkInput {
    Constant,
    Request,
    Body,
    /// `::honig::Exchange`: `$url`, `$method`, `$statusCode`, headers and bodies.
    Exchange,
}

/// Returns a link parameter or `requestBody` value as an `Option<serde_json::Value>`
/// expression and the inputs that it uses. Strings may embed runtime
/// expressions in `{}` (`/orders/{$response.body#/id}`). A string that starts
/// with `$` is one expression.
pub(crate) fn link_source(op: &Operation, expr: &serde_json::Value) -> (TokenStream, BTreeSet<LinkInput>) {
    let Some(text) = expr.as_str() else {
        let json = json_tokens(expr);
        return (quote!(Some(#json)), BTreeSet::from([LinkInput::Constant]));
    };
    if text.starts_with('$') {
        let (src, input) = expression_source(op, text, true);
        return (src, BTreeSet::from([input]));
    }
    template_source(op, text, true)
}

/// Returns `text` as a runtime expression template. `{$...}` parts are evaluated and the
/// rest is literal. `body`: whether a response body `body` is in scope.
pub(crate) fn template_source(op: &Operation, text: &str, body: bool) -> (TokenStream, BTreeSet<LinkInput>) {
    let (literals, exprs) = split_template(text);
    if exprs.is_empty() {
        let s = lit(text);
        return (quote!(Some(serde_json::Value::String(#s.to_owned()))), BTreeSet::from([LinkInput::Constant]));
    }
    let mut inputs = BTreeSet::new();
    let values: Vec<TokenStream> = exprs
        .iter()
        .map(|e| {
            let (src, input) = expression_source(op, e, body);
            inputs.insert(input);
            src
        })
        .collect();
    let literals = literals.iter().map(|l| lit(l));
    (quote!(::honig::__private::template(&[#(#literals),*], vec![#(#values),*])), inputs)
}

/// Splits a runtime expression template into literals and the expressions
/// between them (`literals.len() == exprs.len() + 1`). Only `{$...}` is an
/// expression: other braces stay literal.
pub(crate) fn split_template(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut literals, mut exprs) = (vec![], vec![]);
    let mut rest = text;
    let mut lit_acc = String::new();
    while let Some((before, after)) = rest.split_once("{$") {
        let Some((expr, tail)) = after.split_once('}') else { break };
        lit_acc.push_str(before);
        literals.push(std::mem::take(&mut lit_acc));
        exprs.push(format!("${expr}"));
        rest = tail;
    }
    lit_acc.push_str(rest);
    literals.push(lit_acc);
    (literals, exprs)
}

/// Returns one runtime expression. `$request.{path,query,header,cookie}.x` comes from the
/// `Params` of the operation. `$response.body` comes from `body` (when in scope).
/// Everything else comes from the `::honig::Exchange`.
pub(crate) fn expression_source(op: &Operation, text: &str, body: bool) -> (TokenStream, LinkInput) {
    if body && let Some(rest) = text.strip_prefix("$response.body") {
        let ptr = lit(rest.strip_prefix('#').unwrap_or(""));
        return (quote!(body.pointer(#ptr).cloned()), LinkInput::Body);
    }
    if let Some(key) = text.strip_prefix("$request.")
        && !key.starts_with("body")
        && let Some(p) = op.link_param(key)
    {
        let f = snake_ident(&p.name);
        return (
            quote!(serde::Serialize::serialize(&request.#f, serde_json::value::Serializer).ok()),
            LinkInput::Request,
        );
    }
    let e = lit(text);
    (quote!(exchange.eval(#e)), LinkInput::Exchange)
}

/// One value of a link for a field of the target's `Params`, and whether it is an `Option`.
struct LinkValue {
    expr: TokenStream,
    optional: bool,
}

/// What a link function reads.
#[derive(Default)]
struct LinkReads {
    inputs: BTreeSet<LinkInput>,
    /// The response body as JSON: an expression that no typed path reaches reads it.
    json_body: bool,
    /// The decoded response headers, by wire name in lowercase: the argument and its type.
    headers: Vec<(String, proc_macro2::Ident, TokenStream)>,
    /// The argument names in use.
    taken: BTreeSet<String>,
    /// A header argument refers to `types`.
    header_types: bool,
}

/// Returns the argument by which a link function accepts the decoded header `h`.
fn header_arg(space: &Space<'_>, h: &ResponseHeader, reads: &mut LinkReads) -> proc_macro2::Ident {
    let wire = h.wire.to_ascii_lowercase();
    if let Some((_, name, _)) = reads.headers.iter().find(|(w, _, _)| *w == wire) {
        return name.clone();
    }
    let name = snake_ident(&crate::ir::names::unique(h.name.clone(), &mut reads.taken));
    reads.header_types |= mentions(&h.ty).0;
    reads.headers.push((wire, name.clone(), ty(space, &h.ty, true)));
    name
}

/// Returns the value of `expr` for a field of type `target`: typed where the expression is a request parameter of the
/// same type or a chain of properties of the response body, else decoded from its JSON.
fn link_value(
    space: &Space<'_>,
    op: &Operation,
    resp: &Resp,
    expr: &serde_json::Value,
    target: &Ty,
    reads: &mut LinkReads,
) -> LinkValue {
    let body = single_body(resp);
    if let Some(text) = expr.as_str() {
        if let Some(wire) = text.strip_prefix("$response.header.")
            && let Some(h) = resp.headers.iter().find(|h| h.wire.eq_ignore_ascii_case(wire))
            && space.expanded(h.ty.non_null()) == space.expanded(target)
        {
            let name = header_arg(space, h, reads);
            return LinkValue { expr: quote!(#name), optional: h.ty.is_option() };
        }
        if let Some(key) = text.strip_prefix("$request.")
            && !key.starts_with("body")
            && let Some(p) = op.link_param(key)
            && space.expanded(p.ty.non_null()) == space.expanded(target)
        {
            reads.inputs.insert(LinkInput::Request);
            let f = snake_ident(&p.name);
            let optional = p.ty.is_option();
            let expr = owned(space, &p.ty, false, quote!(request.#f));
            return LinkValue { expr, optional };
        }
        if let (Some(rest), Some(body)) = (text.strip_prefix("$response.body"), body)
            && let Some(value) = body_path(space, body, rest.strip_prefix('#').unwrap_or(""), target)
        {
            reads.inputs.insert(LinkInput::Body);
            return value;
        }
    }
    let (src, inputs) = link_source(op, expr);
    reads.json_body |= inputs.contains(&LinkInput::Body);
    reads.inputs.extend(inputs);
    LinkValue { expr: quote!((#src).and_then(::honig::__private::link_value)), optional: true }
}

/// Returns the value at `pointer` in a response body of type `body` when every step is a property of a struct and the
/// last one has the type `target`. A required property keeps the value; an optional one makes it an `Option`.
fn body_path(space: &Space<'_>, body: &Ty, pointer: &str, target: &Ty) -> Option<LinkValue> {
    let mut ty = body;
    let mut expr = quote!(response);
    let mut optional = false;
    for step in pointer.split('/').skip(1) {
        let step = step.replace("~1", "/").replace("~0", "~");
        let Ty::Named(id) = space.types.unalias(ty) else { return None };
        let Kind::Struct(s) = &space.types.defs.get(id.0)?.kind else { return None };
        let field = s.fields.iter().find(|f| f.wire == step)?;
        let f = snake_ident(&field.name);
        let (value, stored) = crate::emit::rust::types::field_value(space, field);
        let inner = value.non_null();
        if matches!(inner, Ty::Indirect(_)) {
            return None;
        }
        let read = match stored {
            Some(true) => quote!(.value()),
            Some(false) | None => quote!(.as_ref()),
        };
        let maybe = stored.is_some() || value.is_option();
        expr = match (optional, maybe) {
            (false, false) => quote!(#expr.#f),
            (false, true) => quote!(#expr.#f #read),
            (true, false) => quote!(#expr.map(|v| &v.#f)),
            (true, true) => quote!(#expr.and_then(|v| v.#f #read)),
        };
        optional |= maybe;
        ty = inner;
    }
    if pointer.is_empty() || space.expanded(ty) != space.expanded(target) {
        return None;
    }
    let expr = owned(space, ty, optional, expr);
    Some(LinkValue { expr, optional })
}

/// Returns `expr` as an owned value of type `t`: copied where `t` is `Copy`, else cloned. `borrowed`: `expr` is an
/// `Option` of a reference.
fn owned(space: &Space<'_>, t: &Ty, borrowed: bool, expr: TokenStream) -> TokenStream {
    let copy = crate::emit::rust::types::access::is_copy(space, t);
    match (borrowed, copy) {
        (false, true) => expr,
        (false, false) => quote!(#expr.clone()),
        (true, true) => quote!(#expr.copied()),
        (true, false) => quote!(#expr.cloned()),
    }
}

/// Returns the field of a value that the link gives: `?` on a missing required value (and sets `some`), `Some` around
/// a present optional one.
fn given_init(field: &TokenStream, value: &LinkValue, required: bool, some: &mut bool) -> TokenStream {
    let expr = &value.expr;
    match (required, value.optional) {
        (true, true) => {
            *some = true;
            quote!(#field: #expr?,)
        }
        (false, false) => quote!(#field: Some(#expr),),
        _ => quote!(#field: #expr,),
    }
}

/// Returns the arguments that the link reads, and the line that turns a typed response body into JSON when the link
/// reads it as JSON.
fn link_inputs(
    space: &Space<'_>,
    body: Option<&Ty>,
    reads: &LinkReads,
    uses_types: &mut bool,
) -> (Vec<TokenStream>, Option<TokenStream>) {
    let mut params = vec![];
    if reads.inputs.contains(&LinkInput::Request) {
        params.push(quote!(request: &super::Params));
    }
    if reads.inputs.contains(&LinkInput::Body) {
        match body {
            Some(response) => {
                let typed = ty(space, response, true);
                *uses_types |= mentions(response).0;
                params.push(quote!(response: &#typed));
            }
            None => params.push(quote!(response: &serde_json::Value)),
        }
    }
    *uses_types |= reads.header_types;
    params.extend(reads.headers.iter().map(|(_, name, typed)| quote!(#name: #typed)));
    if reads.inputs.contains(&LinkInput::Exchange) {
        params.push(quote!(exchange: &::honig::Exchange<'_>));
    }
    let json = reads.json_body.then(|| match body {
        Some(_) => quote!(let body = serde_json::to_value(response).unwrap_or_default();),
        None => quote!(let body = response;),
    });
    (params, json)
}

/// Returns the type of the body of `resp` when it declares one media type.
fn single_body(resp: &Resp) -> Option<&Ty> {
    match &resp.contents[..] {
        [content] => Some(&content.ty),
        _ => None,
    }
}

/// Returns the function of one link: the `Params` of its target from what the link reads, with an argument for each
/// required value that the link does not give. `Option<Params>` when a required value may be missing.
fn link_fn(
    space: &Space<'_>,
    op: &Operation,
    resp: &Resp,
    link: &Link,
    target: &Operation,
    name: &proc_macro2::Ident,
) -> (TokenStream, bool) {
    let body = single_body(resp);
    let mut reads = LinkReads::default();
    for name in ["request", "response", "exchange", "body"] {
        reads.taken.insert(name.to_owned());
    }
    reads.taken.extend(target.params.iter().map(|p| p.name.key()));
    let mut uses_types = false;
    let (mut inits, mut args, mut some) = (vec![], vec![], false);
    let tm = snake_ident(&target.name);
    for param in &target.params {
        let field = snake_ident(&param.name);
        let given = link.params.iter().find(|(key, _)| target.link_param(key).is_some_and(|q| q.name == param.name));
        match given {
            Some((_, expr)) => {
                let value = link_value(space, op, resp, expr, param.ty.non_null(), &mut reads);
                inits.push(given_init(&quote!(#field), &value, !param.ty.is_option(), &mut some));
            }
            None if is_required_param(space, param) => {
                let typed = ty(space, &param.ty, true);
                uses_types |= mentions(&param.ty).0;
                args.push(quote!(#field: #typed));
                inits.push(quote!(#field,));
            }
            None => inits.push(param_init(space, param, &field)),
        }
    }
    if let Some(target_body) = target.body.as_ref() {
        let single = target_body.contents.len() == 1;
        let name = body_ty(space, &target_body.contents, "Body");
        let typed = if single { name } else { quote!(super::super::#tm::#name) };
        match (&link.request_body, single) {
            (Some(expr), true) => {
                let value = link_value(space, op, resp, expr, &target_body.contents[0].ty, &mut reads);
                inits.push(given_init(&quote!(body), &value, target_body.required, &mut some));
            }
            _ if target_body.required => {
                uses_types |= single && mentions(&target_body.contents[0].ty).0;
                args.push(quote!(body: #typed));
                inits.push(quote!(body,));
            }
            _ => inits.push(quote!(body: None,)),
        }
    }
    inits.extend(part_types_init(target));
    if chooses_media(target) {
        inits.push(quote!(media: super::super::#tm::Media::ALL[0],));
    }
    let (params, json) = link_inputs(space, body, &reads, &mut uses_types);
    let doc = doc_opt(link.doc.as_deref());
    let out = quote!(super::super::#tm::Params);
    let (ret, value) = if some {
        (quote!(Option<#out>), quote!(Some(#out { #(#inits)* })))
    } else {
        (out.clone(), quote!(#out { #(#inits)* }))
    };
    let server = link.server.as_deref().map(|url| {
        let (konst, url) = (format_ident!("{}_SERVER", name.to_string().to_uppercase()), lit(url));
        quote!(pub const #konst: &str = #url;)
    });
    let all = params.iter().chain(&args);
    (
        quote! {
            #server
            #doc
            #[must_use]
            pub fn #name(#(#all),*) -> #ret {
                #json
                #value
            }
        },
        uses_types,
    )
}

/// Returns `pub mod links`: one function per response link that returns the `Params` of the linked operation.
pub(crate) fn links_mod(api: &Api, space: &Space<'_>, op: &Operation) -> Option<TokenStream> {
    let mut taken = BTreeSet::new();
    let mut fns = vec![];
    let mut uses_types = false;
    for r in &op.responses {
        for l in &r.links {
            let Some(target) = link_target(api, &l.target) else { continue };
            let name = format_ident!("{}", snake(&crate::ir::names::unique(Name::new(&l.name), &mut taken)));
            let (f, types) = link_fn(space, op, r, l, target, &name);
            uses_types |= types;
            fns.push(f);
        }
    }
    let types_import = uses_types.then(|| {
        quote!(
            use super::super::super::types;
        )
    });
    (!fns.is_empty()).then(|| {
        quote! {
            pub mod links {
                #types_import
                #(#fns)*
            }
        }
    })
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
        let (src, inputs) = template_source(op, expression, false);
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

/// Returns `Params::new(required...)`: the one constructor that every operation gets. Path
/// parameters come first in URL-template order. Reordering them changes the
/// URL. So arguments cannot silently swap. Then comes every other parameter that
/// has neither `Option` nor a usable spec `default`. Then a required body.
/// Everything else starts at its default. With no arguments `Default` calls it.
pub(crate) fn params_new(space: &Space<'_>, op: &Operation) -> TokenStream {
    let is_arg = |p: &Param| is_required_param(space, p);
    let args = new_args(space, op);
    let body = op.body.as_ref().filter(|b| b.required).map(|b| body_ty(space, &b.contents, "Body"));
    let count = args.len() + usize::from(body.is_some());
    let arg_list = args.iter().map(|p| new_arg(space, p));
    let blob = op.body.as_ref().is_some_and(|b| b.required && matches!(&b.contents[..], [c] if blob(c)));
    let body_arg = body.as_ref().map(|t| if blob { quote!(body: impl Into<#t>) } else { quote!(body: #t) });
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
    let setters = op.params.iter().filter(|p| !is_required_param(space, p)).map(|p| {
        let (n, set) = (snake_ident(&p.name), builder_setter(&p.name));
        let t = ty(space, p.ty.non_null(), true);
        let (arg, value) = if converts(space, p.ty.non_null()) { (quote!(impl Into<#t>), quote!(value.into())) } else { (t, quote!(value)) };
        let value = if p.ty.is_option() { quote!(Some(#value)) } else { value };
        let doc = format!("Sets `{n}`.");
        let dep = p.deprecated.then(|| {
            quote!(#[deprecated] #[allow(clippy::allow_attributes, deprecated, reason = "it sets a deprecated parameter")])
        });
        quote! {
            #[doc = #doc]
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
            /// Sets `body`.
            #[must_use]
            pub fn body(mut self, value: impl Into<#t>) -> Self {
                self.body = Some(value.into());
                self
            }
        }
    });
    let part_types_setter = chooses_part_types(op).then(|| {
        quote! {
            /// Sets the media type of each part.
            #[must_use]
            pub fn part_types(mut self, value: ::honig::PartTypes) -> Self {
                self.part_types = value;
                self
            }
        }
    });
    let media_setter = chooses_media(op).then(|| {
        quote! {
            /// Sets the media type of the body.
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

/// Returns the arguments of `Params::new` in order: path parameters by their place in the URL, then every other
/// parameter that has neither `Option` nor a usable spec `default`.
fn new_args<'a>(space: &Space<'_>, op: &'a Operation) -> Vec<&'a Param> {
    let mut args: Vec<&Param> = op.params.iter().filter(|p| is_required_param(space, p)).collect();
    // A stable sort. Path parameters go by URL position and the rest in declaration order after them.
    args.sort_by_key(|p| {
        if p.location == Location::Path { op.path.find(&format!("{{{}}}", p.wire)).unwrap_or(0) } else { usize::MAX }
    });
    args
}

/// Is `p` an argument of `Params::new` and a required value of its builder?
fn is_required_param(space: &Space<'_>, p: &Param) -> bool {
    p.location == Location::Path || (!p.ty.is_option() && spec_default(space, p).is_none())
}

/// Can `Params::new` accept the required values by position? Only when no two of them have one type, aliases followed
/// ([`Space::distinct`]): then a swap is a type error. A required value of a checked type is made with its own
/// `try_from` first. A body of several media types is an enum of its own, which no parameter has.
fn params_new_is_safe(space: &Space<'_>, op: &Operation) -> bool {
    let mut types: Vec<&Ty> = new_args(space, op).iter().map(|p| &p.ty).collect();
    if let Some([one]) = op.body.as_ref().filter(|b| b.required).map(|b| b.contents.as_slice()) {
        types.push(&one.ty);
    }
    space.distinct(&types)
}

/// Returns `builders::Params`: each parameter by name through `::honig::typestate_builder!`, with `Params::builder()`.
/// An operation without parameters or body has none.
pub(crate) fn params_builder(space: &Space<'_>, op: &Operation) -> Option<TokenStream> {
    if op.params.is_empty() && op.body.is_none() {
        return None;
    }
    let member = |p: &Param| Member::new(&p.name, ty(space, &p.ty, true), &p.wire);
    let mut required: Vec<TokenStream> =
        new_args(space, op).into_iter().enumerate().map(|(i, p)| member(p).required(i)).collect();
    let body_member = |t: &TokenStream| Member::new(&Name::new("body"), t.clone(), "body");
    let body = op.body.as_ref().map(|b| match &b.contents[..] {
        [c] => (b.required, content_ty(space, c)),
        _ => (b.required, quote!(super::Body)),
    });
    if let Some((true, t)) = &body {
        required.push(body_member(t).required(required.len()));
    }
    let mut optional: Vec<TokenStream> = Vec::new();
    for p in op.params.iter().filter(|p| !is_required_param(space, p)) {
        let (t, wrap, start) = if p.ty.is_option() {
            (ty(space, p.ty.non_null(), true), quote!(some), quote!(None))
        } else {
            (ty(space, &p.ty, true), quote!(value), param_start(space, p))
        };
        optional.push(Member::new(&p.name, t, &p.wire).optional(&wrap, &start));
    }
    if let Some((false, t)) = &body {
        optional.push(body_member(t).optional(&quote!(some), &quote!(None)));
    }
    let mut fixed: Vec<TokenStream> = Vec::new();
    if chooses_part_types(op) {
        fixed.push(quote!(part_types: ::honig::PartTypes::new()));
    }
    if chooses_media(op) {
        fixed.push(quote!(media: super::Media::ALL[0]));
    }
    let bodies = op.body.iter().flat_map(|b| &b.contents).map(|c| &c.ty);
    // A body of several media types is `super::Body`, which needs no import.
    let single = op.body.iter().filter_map(|b| if let [c] = &b.contents[..] { Some(&c.ty) } else { None });
    let uses_types = op.params.iter().map(|p| &p.ty).chain(single).any(|t| mentions(t).0);
    let types_import = super::shared::types_import(uses_types);
    let parses = op.params.iter().map(|p| &p.ty).chain(bodies).any(|t| parses(space, t));
    let plain = (!parses).then(|| quote!(plain));
    Some(quote! {
        pub mod builders {
            #types_import
            ::honig::typestate_builder! {
                #plain Params => super::Params;
                required { #(#required),* }
                optional { #(#optional),* }
                fixed { #(#fixed),* }
            }
        }
    })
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
        Kind::IntEnum(values) => values.iter().any(|(_, v)| d.as_i64() == Some(*v)),
        // A number default is the tuple of its literal. A string one is built at run time.
        Kind::Checked(c) => !matches!(c.base, Ty::Leaf(Leaf::String | Leaf::Decimal | Leaf::Decimal128)),
        Kind::Struct(_) | Kind::Alias(_) | Kind::Union(_) | Kind::Newtype(_) | Kind::Const(_) | Kind::Pending => false,
    }
}

/// Returns `METHOD`, `PATH` and `Params`.
pub(crate) fn params_struct(space: &Space<'_>, op: &Operation, conveniences: bool, serves: bool) -> TokenStream {
    let (method, path) = (lit(&op.method), lit(&op.path));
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
    // The server builds its `OperationSpec` of a path operation from them.
    let name = lit(&snake(&op.name));
    let consts = (conveniences || serves)
        .then(|| quote!(pub const NAME: &str = #name; pub const METHOD: &str = #method; pub const PATH: &str = #path;));
    quote! {
        #consts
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
    let eq = responses_eq(space, op.responses.iter());
    let variant = |(i, r): (usize, &Resp)| {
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
    };
    let variants = op.responses.iter().enumerate().map(variant);
    let failures = op.responses.iter().enumerate().filter(|(_, r)| !r.is_success()).map(variant);
    items.push(quote! {
        #[derive(Debug, Clone, PartialEq, #eq)]
        pub enum Response {
            #(#variants)*
        }
    });
    let failure_eq = responses_eq(space, op.responses.iter().filter(|r| !r.is_success()));
    items.extend(error_type(op, failures, failure_eq.as_ref()));
    for r in op.responses.iter().filter(|r| status_code(r).is_none()) {
        let name = status_enum(r);
        let codes = variant_codes(op, r);
        if let Some(shared) = shared_status_enum(api, r, &codes) {
            items.push(shared);
            continue;
        }
        items.push(status_set(op, r, &name));
    }
    items.push(response_error(op, "Response", |_| true));
    items.extend(constructors(space, op, bx));
    items.extend(into_result(space, op, bx));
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
    let doc = format!("The codes of [`{name}`].");
    quote! {
        #[doc = #doc]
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
fn constructors(space: &Space<'_>, op: &Operation, bx: &Boxing) -> Option<TokenStream> {
    let fns: Vec<TokenStream> = (op.responses.iter().enumerate())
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
        .collect();
    (!fns.is_empty()).then(|| quote!(impl Response { #(#fns)* }))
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

/// Returns `Display` and `Error` for `Response`: its status and variant, so that `?` turns it into any error type. A
/// body that decodes from one text media type follows as compact JSON, whole: the server's message stays in the error.
fn response_error(op: &Operation, name: &str, keep: impl Fn(&Resp) -> bool) -> TokenStream {
    let name = format_ident!("{name}");
    let arms = op.responses.iter().filter(|r| keep(r)).map(|r| {
        let variant = pascal_ident(&r.variant);
        let shown = matches!(r.contents.as_slice(), [c] if matches!(c.kind, MediaKind::Json | MediaKind::Text | MediaKind::Xml | MediaKind::Form));
        let body = shown.then(|| quote!(::honig::__private::JsonText(body)));
        match (status_code(r), body) {
            (Some(code), None) => {
                let (pattern, text) = (any_of(r), lit(&format!("status {code} ({})", pascal(&r.variant))));
                quote!(#pattern => #text,)
            }
            (Some(code), Some(body)) => {
                let text = lit(&format!("status {code} ({}): {{}}", pascal(&r.variant)));
                let pattern = match variant_shape(r) {
                    VariantShape::Tuple => quote!(Self::#variant(body)),
                    VariantShape::Unit | VariantShape::Struct => quote!(Self::#variant { body, .. }),
                };
                quote!(#pattern => format_args!(#text, #body),)
            }
            (None, None) => {
                let text = lit(&format!("status {{}} ({})", pascal(&r.variant)));
                quote!(Self::#variant { status, .. } => format_args!(#text, status.as_u16()),)
            }
            (None, Some(body)) => {
                let text = lit(&format!("status {{}} ({}): {{}}", pascal(&r.variant)));
                quote!(Self::#variant { status, body, .. } => format_args!(#text, status.as_u16(), #body),)
            }
        }
    });
    quote!(::honig::response_error!(#name { #(#arms)* });)
}

/// Returns the names of the fields of a struct variant: the status of a range, the body, then each header.
fn fields_of(r: &Resp) -> Vec<proc_macro2::Ident> {
    let status = status_code(r).is_none().then(|| format_ident!("status"));
    let body = (!r.contents.is_empty()).then(|| format_ident!("body"));
    status.into_iter().chain(body).chain(r.headers.iter().map(|h| snake_ident(h.name()))).collect()
}

/// Returns the `ErrorResponse` of `op` and its conversion into a `ClientError`: an enum of its `failures`, `Infallible` when it
/// declares none, nothing when it declares no success either.
fn error_type(
    op: &Operation,
    failures: impl Iterator<Item = TokenStream>,
    eq: Option<&TokenStream>,
) -> Option<TokenStream> {
    if op.responses.iter().all(Resp::is_success) {
        return Some(quote! {
            /// No declared answer is a failure: [`Response::into_result`] never returns `Err`.
            pub type ErrorResponse = std::convert::Infallible;
        });
    }
    let into_client = error_into_client(op);
    op.responses.iter().any(Resp::is_success).then(|| {
        quote! {
            /// A declared answer that is no success: what [`Response::into_result`] returns as `Err`. `?` turns it into
            /// a `ClientError::ErrorResponse`.
            #[derive(Debug, Clone, PartialEq, #eq)]
            pub enum ErrorResponse {
                #(#failures)*
            }
            #into_client
        }
    })
}

/// Returns `From<ErrorResponse> for ClientError`: `ErrorResponse` with the status and the boxed answer.
fn error_into_client(op: &Operation) -> TokenStream {
    let arms = op.responses.iter().filter(|r| !r.is_success()).map(|r| match status_code(r) {
        Some(code) => {
            let pattern = any_of(r);
            quote!(#pattern => #code,)
        }
        None => {
            let variant = pascal_ident(&r.variant);
            quote!(Self::#variant { status, .. } => status.as_u16(),)
        }
    });
    let display = response_error(op, "ErrorResponse", |r| !r.is_success());
    quote! {
        #display
        ::honig::error_status!(ErrorResponse { #(#arms)* });
    }
}

/// A response of an operation and its index among the responses.
type Numbered<'a> = (usize, &'a Resp);

/// Returns `into_result`: the response as `Ok` when it is the success, else a `ClientError::ErrorResponse` with its
/// status and itself, boxed. One success gives what it carries: nothing, its body, its one header, or `Success` with a
/// field for each. Several successes, or the `2XX` range, give the response itself.
fn into_result(space: &Space<'_>, op: &Operation, bx: &Boxing) -> Option<TokenStream> {
    let (successes, failures): (Vec<Numbered<'_>>, Vec<Numbered<'_>>) =
        op.responses.iter().enumerate().partition(|(_, r)| r.is_success());
    let failed = failures.iter().map(|(_, r)| {
        let variant = pascal_ident(&r.variant);
        match variant_shape(r) {
            VariantShape::Unit => quote!(Self::#variant => Err(ErrorResponse::#variant),),
            VariantShape::Tuple => quote!(Self::#variant(body) => Err(ErrorResponse::#variant(body)),),
            VariantShape::Struct => {
                let fields = fields_of(r);
                quote!(Self::#variant { #(#fields),* } => Err(ErrorResponse::#variant { #(#fields),* }),)
            }
        }
    });
    let mut several = None;
    let (success, arm, item) = match successes[..] {
        [] => return None,
        [(index, resp)] if status_code(resp).is_some() => one_success(space, resp, bx.resp[index]),
        _ => {
            let patterns = or_pattern(&successes.iter().map(|(_, r)| any_of(r)).collect::<Vec<_>>());
            several =
                Some(quote!(#[doc = ""] #[doc = " Several answers are a success, so `Ok` is the response itself."]));
            (quote!(Self), quote!(success @ #patterns => Ok(success),), None)
        }
    };
    // A `Result` whose `Err` is uninhabited is no `#[must_use]` type for clippy.
    let must_use = failures.is_empty().then(|| quote!(#[must_use]));
    Some(quote! {
        #item
        impl Response {
            /// Returns the success as `Ok` and any other declared answer as [`ErrorResponse`].
            #several
            #must_use
            pub fn into_result(self) -> Result<#success, ErrorResponse> {
                match self { #arm #(#failed)* }
            }
        }
    })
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
                /// The body and the headers of the success, which [`Response::into_result`] returns.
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
mod tests {
    /// A template splits at each `{$..}` into one more literal than expressions. Other braces stay literal.
    #[test]
    fn a_template_splits_at_each_expression() {
        let (literals, exprs) = super::split_template("/orders/{$request.path.id}/{lines}?at={$response.body#/at}");
        assert_eq!(literals, ["/orders/", "/{lines}?at=", ""]);
        assert_eq!(exprs, ["$request.path.id", "$response.body#/at"]);
        assert_eq!(super::split_template("{$open"), (vec!["{$open".to_owned()], vec![]), "an unclosed expression");
    }
}
