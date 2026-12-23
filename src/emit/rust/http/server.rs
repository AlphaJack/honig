//! `server.rs`: the `Api` trait, the router and the server adapters.

mod auth;
mod encode;
mod errors;
mod params;
mod router;

pub(crate) use auth::*;
pub(crate) use encode::*;
pub(crate) use errors::*;
pub(crate) use params::*;
pub(crate) use router::*;

use honig::http::{Method, StatusCode};
use proc_macro2::TokenStream;
use quote::quote;

use super::security::Securities;
use super::shared::{DISPATCH_CHUNK, boxed_bodies, hook_name, is_path, op_path, op_static, operation_variant};
use crate::emit::rust::asyncapi::ws::channels::socket_variants;
use crate::emit::rust::names::snake;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, snake_ident};
use crate::emit::rust::syntax::{ident, lit, type_ident};
use crate::ir::Api;
use crate::ir::http::{Location, OpKind, Operation, Status};
use crate::ir::media::MediaKind;
use crate::ir::names::Name;
use crate::ir::types::TypeId;
use crate::requirement::Requirement;

/// Returns the methods of the `Api` of the path operations, or of `webhooks::Api` for `hooks`, that are no operation. Then
/// the functions of its module, with the arguments of the one that calls the function of each operation: a local
/// variable hides a function of its name.
pub(crate) fn own_functions(api: &Api, hooks: bool) -> Vec<String> {
    let ops: Vec<&Operation> = api.http.operations.iter().filter(|op| is_path(op) != hooks).collect();
    let schemes = used_schemes(api, &requirements_of(api, &ops, !hooks));
    let mut own: Vec<String> = schemes.iter().map(|(_, variant)| verify_name(variant).to_string()).collect();
    own.extend(["error_response", "call", "req"].map(String::from));
    if hooks {
        own.extend(["serve", "api", "routed", "webhook"].map(String::from));
        return own;
    }
    own.extend(["dispatch", "routes"].map(String::from));
    own.extend((!api.schemes.is_empty()).then(|| "credentials".to_owned()));
    if ops.len() > DISPATCH_CHUNK {
        own.push("at".to_owned());
        own.extend((0..ops.len().div_ceil(DISPATCH_CHUNK)).map(|i| format!("dispatch_{i}")));
    }
    own
}

/// Returns one `Api` trait method. With `allow_unimplemented` it has a default that answers 501.
pub(crate) fn api_method(op: &Operation, allow_unimplemented: bool) -> TokenStream {
    let (doc, name) = (doc_opt(op.doc.as_deref()), snake_ident(&op.name));
    let m = op_path(op);
    let response_ty = quote!(Result<#m::Response, ApiError>);
    // `allow_unimplemented`: operations added to the description
    // answer 501 until implemented instead of failing the build.
    let body = if allow_unimplemented {
        quote!({
            _ = req;
            std::future::ready(Err(::honig::__private::not_implemented()))
        })
    } else {
        quote!(;)
    };
    let req = request_ty(op, &m);
    quote! {
        #doc
        fn #name(&self, req: #req)
            -> impl Future<Output = #response_ty> + Send #body
    }
}

/// Returns `Request<A>`: what a handler of `op` receives, its parameters, who sent it and its context in one value.
pub(crate) fn request_alias(op: &Operation) -> TokenStream {
    let params = if takes_nothing(op) { quote!(()) } else { quote!(Params) };
    let id = if is_path(op) { quote!(super::Operation) } else { quote!(super::WebhookOperation) };
    if op.security.is_empty() {
        return quote!(pub type Request = ::honig::HandlerRequest<#params, (), #id>;);
    }
    quote!(pub type Request<A> = ::honig::HandlerRequest<#params, Security<A>, #id>;)
}

/// Returns the type of the `req` argument of a handler of `op`: `Request<Self>`, without `Self` for an operation
/// without `security`.
fn request_ty(op: &Operation, m: &TokenStream) -> TokenStream {
    if op.security.is_empty() { quote!(#m::Request) } else { quote!(#m::Request<Self>) }
}

/// Returns the method of the [`Handler`](crate::emit::rust::Handler) of `op`. It refers to the generated module as
/// `api` and to its operations as `ops`.
pub(crate) fn api_handler(op: &Operation) -> TokenStream {
    let (name, m) = (snake_ident(&op.name), op_path(op));
    let answer = quote!(Result<#m::Response, api::ApiError>);
    let req = request_ty(op, &m);
    quote! {
        async fn #name(&self, _req: #req) -> #answer {
            todo!()
        }
    }
}

/// Returns the server trait of `op` as your code names it below the module: `Api` for a path operation,
/// `webhooks::Api` for a webhook or callback.
pub(crate) fn server_trait(op: &Operation) -> &'static str {
    if is_path(op) { "Api" } else { "webhooks::Api" }
}

/// Returns the enum `name` with one variant per operation of `ops`.
/// Returns the variant of each of `ops` with the static of its `OperationSpec`.
pub(crate) fn variants(ops: &[&Operation]) -> Vec<(proc_macro2::Ident, proc_macro2::Ident)> {
    ops.iter().map(|op| (operation_variant(op), op_static(op))).collect()
}

pub(crate) fn operation_type(
    name: &proc_macro2::Ident,
    variants: &[(proc_macro2::Ident, proc_macro2::Ident)],
) -> TokenStream {
    let variants = variants.iter().map(|(v, _)| v);
    quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum #name { #(#variants),* }
    }
}

/// Returns the `impl ::honig::Operation` of the enum `name` and the Honig types typed by it under the names in
/// `aliases`.
fn operation_impl(
    name: &proc_macro2::Ident,
    variants: &[(proc_macro2::Ident, proc_macro2::Ident)],
    aliases: &[(&str, &str)],
) -> TokenStream {
    let arms = variants.iter().map(|(v, info)| quote!(Self::#v => &#info,));
    let aliases = aliases.iter().map(|(alias, base)| {
        let (alias, base) = (ident(alias), ident(base));
        quote!(pub type #alias = ::honig::#base<#name>;)
    });
    quote! {
        impl ::honig::__private::Sealed for #name {}
        impl ::honig::Operation for #name {
            fn op(self) -> &'static ::honig::__private::OperationSpec {
                match self { #(#arms)* }
            }
        }

        #(#aliases)*
    }
}

/// Returns `error_response` of `Api` or `webhooks::Api`: how the API answers a request that the server refuses itself.
/// Where the server's default problem fits every error body of the description ([`default_fits`]), it has a default.
/// Where every error body is one type ([`shared_error_body`]), your impl returns that type. Otherwise it returns the
/// response.
fn error_response_method(rejection: &TokenStream, filled: bool, typed: Option<&TokenStream>) -> TokenStream {
    match typed {
        _ if filled => quote!(fn error_response(rejection: #rejection) -> ::honig::Response { rejection.response() }),
        Some(body) => quote!(fn error_response(rejection: &#rejection) -> #body;),
        None => quote!(fn error_response(rejection: #rejection) -> ::honig::Response;),
    }
}

/// Returns the path of the one error body type of `ops` under `types`, unless the default problem fits.
pub(crate) fn typed_error(
    ops: &[&Operation],
    space: &Space<'_>,
    aliases: &std::collections::BTreeMap<TypeId, TypeId>,
    filled: bool,
    types: &TokenStream,
) -> Option<TokenStream> {
    let id = shared_error_body(ops, space, aliases).filter(|_| !filled)?;
    let name = type_ident(&space.types.get(id).name);
    Some(quote!(#types::#name))
}

/// Returns the `error_renderer` closure: a typed `error_response` goes out through [`honig::RejectedRequest::json`],
/// with the status and headers of the rejection.
fn renderer(typed: bool) -> TokenStream {
    if typed {
        quote!(|rejection| rejection.json(&A::error_response(&rejection)))
    } else {
        quote!(|rejection| A::error_response(rejection))
    }
}

pub(crate) fn server(
    api: &Api,
    space: &Space<'_>,
    aliases: &std::collections::BTreeMap<TypeId, TypeId>,
    opts: &crate::emit::Options,
) -> TokenStream {
    let allow_unimplemented = opts.server.is_some_and(|s| s.allow_unimplemented);
    let header = opts
        .rust
        .binary
        .then(|| quote!(#![allow(dead_code, reason = "the binary may leave webhooks and callbacks unused")]));
    // rustc 1.97 and later report what an `Operations` impl reaches as dead when the impl, `Api` and the response
    // types are all allowed dead code. An impl itself is never reported, so the warning hides nothing.
    let live = opts.rust.binary.then(|| quote!(#[warn(dead_code)]));
    let methods = api.http.operations.iter().filter(|o| is_path(o)).map(|op| api_method(op, allow_unimplemented));
    let filled = default_fits(api, space);
    let path_ops: Vec<&Operation> = api.http.operations.iter().filter(|o| is_path(o)).collect();
    let typed = typed_error(&path_ops, space, aliases, filled, &quote!(super::types));
    let router = router(api, live.as_ref(), &renderer(typed.is_some()));
    let channels = crate::emit::rust::asyncapi::ws::server::api_items(api, space);
    let sockets = crate::emit::rust::asyncapi::ws::server::channel_items(api, space);
    let credential = credential_enum(api);
    // Channels alone still need the router: a handshake reaches them through it.
    let routed = !path_ops.is_empty() || !api.messaging.sockets.is_empty();
    let future = routed.then(|| {
        quote!(
            use ::honig::ApiError;
            use std::future::Future;
        )
    });
    let sec = Securities::new(api);
    let ops = path_ops.iter().map(|op| server_op(api, &sec, op));
    let op_call = routed.then(op_call);
    let socket_specs = if routed { socket_specs(api, &sec) } else { vec![] };
    let webhooks = webhooks(api, space, aliases, &sec, allow_unimplemented, filled, live.as_ref());
    let served = requirements_of(api, &path_ops, true);
    let scope = scope_imports(api, &served, &quote!(super::operations));
    let schemes = scheme_types(api, &served);
    let values =
        scheme_impl(api, &served, &quote!(super::operations::Schemes), &quote!(super::operations::SchemeValue));
    let verify = verify_methods(api, &served, allow_unimplemented);
    // The enum is in `operations.rs`, which client and server share.
    let operations = routed.then(|| {
        let all = [variants(&path_ops), socket_variants(api)].concat();
        let impls = operation_impl(
            &ident("Operation"),
            &all,
            &[("Context", "Context"), ("RejectedRequest", "RejectedRequest")],
        );
        quote!(use super::operations::Operation; #impls)
    });
    let error_response = routed.then(|| error_response_method(&quote!(RejectedRequest), filled, typed.as_ref()));
    let ops_import = crate::emit::rust::http::shared::ops_import(!path_ops.is_empty());
    let error_bodies = error_bodies(api, space, aliases);
    let problem = sends_problem(api).then(problem_type);
    quote! {
        #header
        #ops_import
        #future

        pub trait Api: Send + Sync + Sized + 'static {
            #schemes
            #error_response
            #verify
            #(#methods)*
            #channels
        }

        #sockets

        #operations
        #credential
        #values
        #scope
        #(#error_bodies)*
        #problem

        #webhooks
        #router
        #op_call
        #(#ops)*
        #(#socket_specs)*
    }
}

/// Returns the `Problem` type that a handler returns for an `application/problem+json` error.
fn problem_type() -> TokenStream {
    quote! {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Problem(pub ::honig::Problem);

        impl Problem {
            #[must_use]
            pub fn new(status: ::honig::http::StatusCode, detail: impl Into<String>) -> Self {
                Self(::honig::Problem::new(status, detail))
            }
        }

        impl From<Problem> for ::honig::ApiError {
            fn from(problem: Problem) -> Self {
                ::honig::__private::problem_error(problem.0)
            }
        }
    }
}

/// Returns the `OperationSpec` of each socket's handshake: a `GET` of its address that asks for its `security`.
fn socket_specs(api: &Api, sec: &Securities) -> Vec<TokenStream> {
    let variants = socket_variants(api);
    api.messaging
        .sockets
        .iter()
        .zip(variants)
        .zip(sec.handshakes(api))
        .map(|((channel, (variant, info)), security)| {
            let name = lit(&snake(&Name::new(&variant.to_string())));
            let (route, span) = (lit(&channel.address), lit(&format!("GET {}", channel.address)));
            let new = quote!(::honig::__private::OperationSpec::new(#name, "GET", #route, #span));
            let security = (!channel.security.is_empty()).then(|| quote!(security: #security,));
            let spec = quote!(::honig::__private::OperationSpec { #security socket: true, ..#new });
            quote!(static #info: ::honig::__private::OperationSpec = #spec;)
        })
        .collect()
}

/// Returns `OpCall`: what the router passes to the handler of each operation in `Routes`.
fn op_call() -> TokenStream {
    quote! {
        type OpCall<A> = ::honig::__private::Call<
            Option<::honig::SecurityRequirement<<Routes<A> as ::honig::__private::Operations>::Value>>,
            Operation,
        >;
    }
}

/// Whether the description declares no error schema: a handler of the API then sends RFC 9457 problem details.
pub(crate) fn sends_problem(api: &Api) -> bool {
    !(api.http.operations.iter()).flat_map(|op| op.responses.iter()).any(|r| r.is_error() && !r.contents.is_empty())
}

/// Returns `impl ErrorBody` for each object or union that the JSON body of an error response declares: a handler
/// builds an `ApiError` from one of them.
fn error_bodies(
    api: &Api,
    space: &Space<'_>,
    aliases: &std::collections::BTreeMap<TypeId, TypeId>,
) -> Vec<TokenStream> {
    let mut ids: Vec<TypeId> =
        error_contents(api.http.operations.iter()).filter_map(|c| error_body(c, space, aliases)).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .map(|id| {
            let name = type_ident(&space.types.get(id).name);
            quote! {
                impl ::honig::__private::Sealed for super::types::#name {}
                impl ::honig::ErrorBody for super::types::#name {}
            }
        })
        .collect()
}

/// Returns `route` of the webhook server: the operation of a method under the server's webhook, or why there is none.
fn webhook_route(found: &[TokenStream]) -> TokenStream {
    quote! {
    fn route(&self, method: &str, _: &str) -> Result<(Operation, ::honig::__private::Spans), ::honig::Rejection> {
        match (self.webhook, method) {
            #(#found)*
            (webhook, _) => {
                let allowed: Vec<&'static str> =
                    METHODS.iter().filter(|(w, _)| *w == webhook).map(|(_, m)| *m).collect();
                Err(if allowed.is_empty() {
                    ::honig::Rejection::NotFound
                } else {
                    ::honig::Rejection::MethodNotAllowed(allowed)
                })
            }
        }
    }
    }
}

/// Returns the `webhooks` module: its `Api` trait and the server of each webhook or callback when the description declares any.
fn webhooks(
    api: &Api,
    space: &Space<'_>,
    aliases: &std::collections::BTreeMap<TypeId, TypeId>,
    sec: &Securities,
    allow_unimplemented: bool,
    filled: bool,
    live: Option<&TokenStream>,
) -> Option<TokenStream> {
    let hooks: Vec<&Operation> = api.http.operations.iter().filter(|o| !is_path(o)).collect();
    (!hooks.is_empty()).then(|| {
        let methods = hooks.iter().map(|op| api_method(op, allow_unimplemented));
        let checked = requirements_of(api, &hooks, false);
        let schemes = scheme_types(api, &checked);
        let values = scheme_impl(
            api,
            &checked,
            &quote!(super::super::operations::WebhookSchemes),
            &quote!(super::super::operations::WebhookSchemeValue),
        );
        let value = value_type(api, &checked, "SchemeValue");
        let typed = typed_error(&hooks, space, aliases, filled, &quote!(super::super::types));
        let error_response = error_response_method(&quote!(RejectedRequest), filled, typed.as_ref());
        let verify = verify_methods(api, &checked, allow_unimplemented);
        let dispatch = verify_fn(api, &checked, &quote!(&*self.api), &quote!(SchemeValue));
        let hook_enum = hook_variants(&hooks);
        let (found, pairs, arms) = hook_arms(&hook_enum);
        // The enum is in `operations.rs`, which client and server share.
        let operations = operation_impl(
            &ident("Operation"),
            &variants(&hooks),
            &[("Context", "Context"), ("RejectedRequest", "RejectedRequest")],
        );
        let webhook = webhook_enum(&hook_enum);
        let ops = hooks.iter().map(|op| server_op(api, sec, op));
        let op_call = op_call();
        let scopes = scope_imports(api, &checked, &quote!(super::super::operations));
        let route = webhook_route(&found);
        let call = quote! {
            let webhook = self.webhook;
            Box::pin(call.serve(self, Self::api, req, async move |api, routed, call| {
                match (webhook, routed.request.method().as_str()) {
                    #(#arms)*
                    // `route` found the operation first.
                    _ => Ok(::honig::__private::new_response(::honig::http::StatusCode::NOT_FOUND)),
                }
            }))
        };
        let operations_impl = operations_impl(&value, &route, &dispatch, &call, &renderer(typed.is_some()), live);
        // The webhook side under the names of the main side, in a module that says which side.
        quote! {
            pub mod webhooks {
            use super::super::operations as ops;
            use super::super::operations::WebhookOperation as Operation;
            use ::honig::ApiError;
            use std::future::Future;
            #scopes

            pub trait Api: Send + Sync + Sized + 'static {
                #schemes
                #error_response
                #verify
                #(#methods)*
            }

            #webhook

            pub struct Routes<A> {
                api: std::sync::Arc<A>,
                webhook: Webhook,
            }

            impl<A> std::fmt::Debug for Routes<A> {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.debug_struct("Routes").finish_non_exhaustive()
                }
            }

            impl<A> Routes<A> {
                fn api(&self) -> &A {
                    &self.api
                }
            }

            #[must_use]
            pub fn serve<A: Api>(api: std::sync::Arc<A>, webhook: Webhook) -> ::honig::Server<Routes<A>> {
                ::honig::Server::new(Routes { api, webhook })
            }

            #operations
            #values

            #operations_impl

            static METHODS: &[(Webhook, &str)] = &[#(#pairs),*];

            #op_call
            #(#ops)*
            }
        }
    })
}

/// Returns the `use` of the scope enums that the `verify_` methods for `reqs` refer to, from the module `operations`.
fn scope_imports(api: &Api, reqs: &[&Requirement], operations: &TokenStream) -> Option<TokenStream> {
    let scopes: Vec<_> =
        used_schemes(api, reqs).into_iter().filter_map(|(s, _)| super::security::scope_enum(api, s)).collect();
    (!scopes.is_empty()).then(|| quote!(use #operations::{#(#scopes),*};))
}

/// Returns for each operation of `hooks` and its variant: the arm of `route` that finds it, its `(Webhook, method)` pair
/// and the arm of `call` that serves it.
fn hook_arms(hooks: &[(&Operation, proc_macro2::Ident)]) -> (Vec<TokenStream>, Vec<TokenStream>, Vec<TokenStream>) {
    let mut out = (vec![], vec![], vec![]);
    for (op, key) in hooks {
        let (method, v, f) = (lit(op.method.as_str()), operation_variant(op), snake_ident(&op.name));
        out.0.push(quote!((Webhook::#key, #method) => Ok((Operation::#v, ::honig::__private::Spans::default())),));
        out.1.push(quote!((Webhook::#key, #method)));
        out.2.push(quote!((Webhook::#key, #method) => #f(api, routed, call).await,));
    }
    out
}

/// Returns `Webhook`: one variant per webhook and per callback of an operation, of `hook_variants`.
fn webhook_enum(hooks: &[(&Operation, proc_macro2::Ident)]) -> TokenStream {
    let mut seen = std::collections::BTreeSet::new();
    let variants = hooks.iter().filter(|(_, v)| seen.insert(v.to_string())).map(|(_, v)| quote!(#v,));
    quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Webhook {
            #(#variants)*
        }
    }
}

/// Returns each webhook or callback operation of `hooks` with its variant of `Webhook`: the name of a webhook or a
/// callback, and the operation before the name of a callback that two operations declare. Operations of one webhook or
/// callback share a variant.
fn hook_variants<'a>(hooks: &[&'a Operation]) -> Vec<(&'a Operation, proc_macro2::Ident)> {
    let mut taken = std::collections::BTreeSet::new();
    let mut named: Vec<((Option<String>, &str), Name)> = Vec::new();
    let shared = crate::ir::http::shared_callbacks(hooks.iter().map(|op| &op.kind));
    hooks
        .iter()
        .filter_map(|op| {
            let (key, name) = match &op.kind {
                OpKind::Path => return None,
                OpKind::Webhook { name } => ((None, name.as_str()), Name::new(name)),
                OpKind::Callback { parent, name, .. } => {
                    let own =
                        if shared.contains(name.as_str()) { parent.and(&Name::new(name)) } else { Name::new(name) };
                    ((Some(parent.key()), name.as_str()), own)
                }
            };
            let name = match named.iter().find(|(k, _)| *k == key) {
                Some((_, n)) => n.clone(),
                None => {
                    let n = crate::ir::names::unique(name, &mut taken);
                    named.push((key, n.clone()));
                    n
                }
            };
            Some((*op, ident(&crate::emit::rust::names::pascal(&name))))
        })
        .collect()
}

/// Returns whether the server answers `Range` for `op` (`runtime::server::range`). Not when `op` declares a `206` (or
/// `2XX`) or a `Range` parameter: then its handler answers ranges itself.
fn serves_ranges(op: &Operation) -> bool {
    let own_206 = op.responses.iter().any(|r| {
        matches!(r.status, Status::Code(c) if c == StatusCode::PARTIAL_CONTENT) || r.status == Status::Range(2)
    });
    let own_range = op.params.iter().any(|p| p.location == Location::Header && p.location.same_name(&p.wire, "range"));
    let binary =
        op.responses.iter().filter(|r| r.is_success()).flat_map(|r| &r.contents).any(|c| c.kind == MediaKind::Bytes);
    op.method == Method::GET && binary && !own_206 && !own_range
}

/// Returns `security`, `decode_request` and `encode_response` of `op` for its module: who sent a request, the parameters
/// that the server received and the HTTP response that it sends.
pub(crate) fn server_codec(space: &Space<'_>, api: &Api, op: &Operation) -> TokenStream {
    let (m, bx) = (quote!(self), boxed_bodies(space, op));
    let decode = (!takes_nothing(op)).then(|| server_params(space, op, &m, &param_inputs(op)));
    let encode = server_encode(space, op, &m, &bx);
    let security = (!op.security.is_empty()).then(|| security_of(api, op));
    quote!(#security #decode #encode)
}

pub(crate) fn server_op(api: &Api, sec: &Securities, op: &Operation) -> TokenStream {
    let m = op_path(op);
    let name = snake_ident(&op.name);
    let security = sec.of(api, op);
    let op_name = lit(&snake(&op.name));
    let tr = ident("Api");
    let route_text = if op.path.is_empty() { hook_name(op) } else { op.path.clone() };
    let (method, route, span) =
        (lit(op.method.as_str()), lit(&route_text), lit(&format!("{} {route_text}", op.method)));
    let take = taken_media(op).map(|media| {
        let media = media.into_iter().map(|(m, t)| {
            let m = lit(m);
            quote!((#m, #t))
        });
        quote!(takes_body: &[#(#media),*],)
    });
    let info = op_static(op);
    let produces = op.produces().into_iter().map(|(m, _)| lit(m));
    let ranges = serves_ranges(op);
    let arrived = if op.security.is_empty() {
        quote!(::honig::__private::Arrived::new(routed, call).anonymous())
    } else {
        quote!(::honig::__private::Arrived::new(routed, call).signed_in(#m::security)?)
    };
    // Only what differs from `OperationSpec::new`.
    let produces: Vec<proc_macro2::Literal> = produces.collect();
    let set: Vec<TokenStream> = (!op.security.is_empty())
        .then(|| quote!(security: #security,))
        .into_iter()
        .chain(take)
        .chain((!produces.is_empty()).then(|| quote!(produces: &[#(#produces),*],)))
        .chain(ranges.then(|| quote!(ranges: true,)))
        .chain(error_media(op))
        .collect();
    let new = if op.path.is_empty() {
        quote!(::honig::__private::OperationSpec::new(#op_name, #method, #route, #span))
    } else {
        quote!(::honig::op!(#m))
    };
    let op_value = if set.is_empty() { new } else { quote!(::honig::__private::OperationSpec { #(#set)* ..#new }) };
    quote! {
        static #info: ::honig::__private::OperationSpec = #op_value;
        async fn #name<A: #tr>(
            api: &A,
            routed: ::honig::__private::Routed<'_>,
            call: OpCall<A>,
        ) -> Result<::honig::Response, Box<RejectedRequest>> {
            let req = #arrived;
            let req = req.read_body().await?;
            let req = req.decode()?;
            let done = req.call(api, A::#name).await?;
            done.encode()
        }
    }
}
