//! The links of a response: one function per link that returns the `Params` of the linked operation, and the
//! runtime expressions that links and callbacks read.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::super::shared::part_types_init;
use super::super::shared::{body_ty, param_init};
use crate::emit::rust::names::snake;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::snake_ident;
use crate::emit::rust::syntax::{doc_opt, json_tokens, lit, mentions, ty};
use crate::ir::Api;
use crate::ir::http::{Link, LinkTarget, Operation, Resp, ResponseHeader};
use crate::ir::names::Name;
use crate::ir::types::{Kind, Ty};

use super::super::shared::is_required_param;
use crate::json::Pointer;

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
/// `json` is the response body as JSON.
pub(crate) fn link_source(
    op: &Operation,
    expr: &serde_json::Value,
    json: &proc_macro2::Ident,
) -> (TokenStream, BTreeSet<LinkInput>) {
    let Some(text) = expr.as_str() else {
        let json = json_tokens(expr);
        return (quote!(Some(#json)), BTreeSet::from([LinkInput::Constant]));
    };
    if text.starts_with('$') {
        let (src, input) = expression_source(op, text, Some(json));
        return (src, BTreeSet::from([input]));
    }
    template_source(op, text, Some(json))
}

/// Returns `text` as a runtime expression template. `{$...}` parts are evaluated and the
/// rest is literal. `json`: the response body as JSON, when in scope.
pub(crate) fn template_source(
    op: &Operation,
    text: &str,
    json: Option<&proc_macro2::Ident>,
) -> (TokenStream, BTreeSet<LinkInput>) {
    let (literals, exprs) = split_template(text);
    if exprs.is_empty() {
        let s = lit(text);
        return (quote!(Some(serde_json::Value::String(#s.to_owned()))), BTreeSet::from([LinkInput::Constant]));
    }
    let mut inputs = BTreeSet::new();
    let values: Vec<TokenStream> = exprs
        .iter()
        .map(|e| {
            let (src, input) = expression_source(op, e, json);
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
/// `Params` of the operation. `$response.body` comes from `json` (when in scope).
/// Everything else comes from the `::honig::Exchange`.
pub(crate) fn expression_source(
    op: &Operation,
    text: &str,
    json: Option<&proc_macro2::Ident>,
) -> (TokenStream, LinkInput) {
    if let Some(json) = json
        && let Some(rest) = text.strip_prefix("$response.body")
    {
        let ptr = lit(rest.strip_prefix('#').unwrap_or(""));
        return (quote!(#json.pointer(#ptr).cloned()), LinkInput::Body);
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
struct LinkReads {
    inputs: BTreeSet<LinkInput>,
    /// The local that stores the response body as JSON: a name that no argument has.
    json: proc_macro2::Ident,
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
            && let Some(h) = resp.headers.iter().find(|h| h.wire == wire)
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
            && let Some(value) =
                body_path(space, body, &Pointer::from_escaped(rest.strip_prefix('#').unwrap_or("")), target)
        {
            reads.inputs.insert(LinkInput::Body);
            return value;
        }
    }
    let (src, inputs) = link_source(op, expr, &reads.json);
    reads.json_body |= inputs.contains(&LinkInput::Body);
    reads.inputs.extend(inputs);
    LinkValue { expr: quote!((#src).and_then(::honig::__private::link_value)), optional: true }
}

/// Returns the value at `pointer` in a response body of type `body` when every step is a property of a struct and the
/// last one has the type `target`. A required property keeps the value; an optional one makes it an `Option`.
fn body_path(space: &Space<'_>, body: &Ty, pointer: &Pointer, target: &Ty) -> Option<LinkValue> {
    let mut ty = body;
    let mut expr = quote!(response);
    let mut optional = false;
    // The last field when it alone is an `Option`: it is cloned whole.
    let mut whole = None;
    for step in pointer.tokens() {
        let Ty::Named(id) = space.types.unalias(ty) else { return None };
        let Kind::Struct(s) = &space.types.defs.get(id.index())?.kind else { return None };
        let field = s.fields.iter().find(|f| f.wire == step)?;
        let f = snake_ident(&field.name);
        let (value, stored) = crate::emit::rust::types::defaults::field_value(space, field);
        let inner = value.non_null();
        if matches!(inner, Ty::Indirect(_)) {
            return None;
        }
        let read = match stored {
            Some(true) => quote!(.value()),
            Some(false) | None => quote!(.as_ref()),
        };
        let maybe = stored.is_some() || value.is_option();
        whole = (!optional && maybe && stored != Some(true)).then(|| quote!(#expr.#f));
        expr = match (optional, maybe) {
            (false, false) => quote!(#expr.#f),
            (false, true) => quote!(#expr.#f #read),
            (true, false) => quote!(#expr.map(|v| &v.#f)),
            (true, true) => quote!(#expr.and_then(|v| v.#f #read)),
        };
        optional |= maybe;
        ty = inner;
    }
    if pointer.is_root() || space.expanded(ty) != space.expanded(target) {
        return None;
    }
    let expr = whole.map_or_else(|| owned(space, ty, optional, expr), |field| owned(space, ty, false, field));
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
    let json = &reads.json;
    params.extend(reads.headers.iter().map(|(_, name, typed)| quote!(#name: #typed)));
    if reads.inputs.contains(&LinkInput::Exchange) {
        params.push(quote!(exchange: &::honig::Exchange<'_>));
    }
    let json = reads.json_body.then(|| match body {
        Some(_) => quote!(let #json = serde_json::to_value(response).unwrap_or_default();),
        None => quote!(let #json = response;),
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
    let mut taken: BTreeSet<String> = ["request", "response", "exchange", "body"].map(str::to_owned).into();
    taken.extend(target.params.iter().map(|p| p.name.key()));
    let json = snake_ident(&crate::ir::names::unique(Name::new("json"), &mut taken));
    let mut reads =
        LinkReads { inputs: BTreeSet::new(), json, json_body: false, headers: vec![], taken, header_types: false };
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
    if target.chooses_media() {
        inits.push(quote!(media_type: super::super::#tm::MediaType::ALL[0],));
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
