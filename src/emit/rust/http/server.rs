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

use honig::http::StatusCode;
use proc_macro2::TokenStream;
use quote::quote;

use super::security::Securities;
use super::shared::{boxing, hook_name, is_path, op_path, op_static, operation_variant};
use crate::emit::rust::names::snake;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, snake_ident};
use crate::emit::rust::syntax::{ident, lit, type_ident};
use crate::ir::Api;
use crate::ir::http::{Location, OpKind, Operation, Status};
use crate::ir::media::MediaKind;
use crate::ir::names::Name;
use crate::ir::types::{Kind, Ty, TypeId};

/// Returns the doc of an `Api` trait: what a method that the user leaves out does, and with
/// `allow_unimplemented` off, the setting that gives each method a `501` default.
fn api_doc(allow_unimplemented: bool) -> TokenStream {
    let lines: &[&str] = if allow_unimplemented {
        &[" The handlers of the API, one method per operation. A method left out answers `501 Not Implemented`."]
    } else {
        &[
            " The handlers of the API, one method per operation.",
            "",
            " To implement them one at a time, set `server = { allow_unimplemented = true }` in the table of",
            " this module under `[package.metadata.honig]`. Each method then answers `501 Not Implemented`",
            " until you write it.",
        ]
    };
    quote! { #(#[doc = #lines])* }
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

/// Returns `HandlerRequest<A>`: what a handler of `op` receives, its parameters, who sent it and its context in one value.
pub(crate) fn request_alias(op: &Operation) -> TokenStream {
    let params = if takes_nothing(op) { quote!(()) } else { quote!(Params) };
    let id = if is_path(op) { quote!(super::Operation) } else { quote!(super::WebhookOperation) };
    if op.security.is_empty() {
        return quote!(pub type HandlerRequest = ::honig::HandlerRequest<#params, (), #id>;);
    }
    quote!(pub type HandlerRequest<A> = ::honig::HandlerRequest<#params, Security<A>, #id>;)
}

/// Returns the type of the `req` argument of a handler of `op`: `HandlerRequest<Self>`, without `Self` for an operation
/// without `security`.
fn request_ty(op: &Operation, m: &TokenStream) -> TokenStream {
    if op.security.is_empty() { quote!(#m::HandlerRequest) } else { quote!(#m::HandlerRequest<Self>) }
}

/// Returns the method of `op` as your `impl` of the server trait writes it: `async`, with a `todo!()` body. It refers
/// to the generated module as `api` and to its operations as `ops`.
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

/// Whether `op` has nothing to decode from the request: no parameter, no body and one media type to answer in.
fn takes_nothing(op: &Operation) -> bool {
    op.params.is_empty() && op.body.is_none() && !crate::emit::rust::http::shared::chooses_media(op)
}

/// Returns the server trait of `op` as your code names it below the module: `Api` for a path operation,
/// `webhooks::Api` for a webhook or callback.
pub(crate) fn server_trait(op: &Operation) -> &'static str {
    if is_path(op) { "Api" } else { "webhooks::Api" }
}

/// Returns the enum `name` with one variant per operation of `ops`.
pub(crate) fn operation_type(name: &proc_macro2::Ident, ops: &[&Operation]) -> TokenStream {
    let variants = ops.iter().map(|op| operation_variant(op));
    quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum #name { #(#variants),* }
    }
}

/// Returns the `impl ::honig::Operation` of the enum `name` and the Honig types typed by it under the names in
/// `aliases`.
fn operation_impl(name: &proc_macro2::Ident, ops: &[&Operation], aliases: &[(&str, &str)]) -> TokenStream {
    let arms = ops.iter().map(|op| {
        let (v, info) = (operation_variant(op), op_static(op));
        quote!(Self::#v => &#info,)
    });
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
/// Where every error body of the description is one that the server fills by name (RFC 9457 `problem+json`, a text
/// message), it has a default. Otherwise your impl writes it.
fn error_response_method(rejection: &TokenStream, filled: bool) -> TokenStream {
    let body = if filled { quote!({ rejection.response() }) } else { quote!(;) };
    quote! {
        fn error_response(rejection: #rejection) -> ::honig::Response #body
    }
}

pub(crate) fn server(
    api: &Api,
    space: &Space<'_>,
    twins: &std::collections::BTreeMap<usize, usize>,
    opts: &crate::emit::Options,
) -> TokenStream {
    let allow_unimplemented = opts.allow_unimplemented;
    let header = opts.rust.binary.then(|| quote!(#![allow(dead_code, reason = "a binary serves part of the API: its webhooks and callbacks may go unused")]));
    // rustc 1.97 and later report what an `Operations` impl reaches as dead when the impl, `Api` and the response
    // types are all allowed dead code. An impl itself is never reported, so the warning hides nothing.
    let live = opts.rust.binary.then(|| quote!(#[warn(dead_code)]));
    let methods = api.http.operations.iter().filter(|o| is_path(o)).map(|op| api_method(op, allow_unimplemented));
    let api_doc = api_doc(allow_unimplemented);
    let filled = all_filled(api, space);
    let router = router(api, live.as_ref());
    let credential = credential_enum(api);
    let scope = api.schemes.iter().filter_map(|s| super::security::scope_enum(api, s)).collect::<Vec<_>>();
    let scope = (!scope.is_empty()).then(|| quote!(use super::operations::{#(#scope),*};));
    // A description without operations declares no handler and no error of one. The webhook side imports its own.
    let error_schemas = (!api.http.operations.is_empty()).then(|| error_schema_fn(api, space));
    let path_ops: Vec<&Operation> = api.http.operations.iter().filter(|o| is_path(o)).collect();
    let future = (!path_ops.is_empty()).then(|| {
        quote!(
            use ::honig::ApiError;
            use std::future::Future;
        )
    });
    let sec = Securities::new(api);
    let ops = path_ops.iter().map(|op| server_op(api, &sec, op));
    let op_call = (!path_ops.is_empty()).then(op_call);
    let webhooks = webhooks(api, &sec, allow_unimplemented, filled, live.as_ref());
    let schemes = scheme_types(api, &path_ops);
    let values = scheme_value_enum(api, &path_ops, "SchemeValue", "Api");
    let verify = verify_methods(api, &path_ops, allow_unimplemented);
    // The enum is in `operations.rs`, which client and server share.
    let operations = (!path_ops.is_empty()).then(|| {
        let impls = operation_impl(
            &ident("Operation"),
            &path_ops,
            &[("Context", "Context"), ("RejectedRequest", "RejectedRequest")],
        );
        quote!(use super::operations::Operation; #impls)
    });
    let error_response = (!path_ops.is_empty()).then(|| error_response_method(&quote!(RejectedRequest), filled));
    let ops_import = crate::emit::rust::http::shared::ops_import(api).filter(|_| !path_ops.is_empty());
    let error_bodies = error_bodies(api, space, twins);
    let problem = sends_problem(api).then(|| {
        quote! {
            /// RFC 9457 problem details: the error body of this API, whose description declares no error schema.
            /// `ApiError::from(Problem::new(StatusCode::NOT_FOUND, "no such order"))`.
            #[derive(Debug, Clone, PartialEq, Eq)]
            pub struct Problem(pub ::honig::Problem);

            impl Problem {
                /// Returns the problem of `status` with what went wrong: `about:blank`, its reason phrase as the title.
                #[must_use]
                pub fn new(status: ::honig::http::StatusCode, detail: impl Into<String>) -> Self {
                    Self(::honig::Problem::new(status, detail))
                }
            }

            /// The error whose body is the problem, with its status and headers.
            impl From<Problem> for ::honig::ApiError {
                fn from(problem: Problem) -> Self {
                    ::honig::__private::problem_error(problem.0)
                }
            }
        }
    });
    quote! {
        #header
        #ops_import
        #future

        #api_doc
        pub trait Api: Send + Sync + Sized + 'static {
            #schemes
            #error_response
            #verify
            #(#methods)*
        }

        #operations
        #credential
        #values
        #scope
        #error_schemas
        #(#error_bodies)*
        #problem

        #webhooks
        #router
        #op_call
        #(#ops)*
    }
}

/// Returns `OpCall`: what the router passes to the handler of each operation in `Routes`.
fn op_call() -> TokenStream {
    quote! {
        type OpCall<A> = ::honig::__private::Call<
            Option<::honig::SatisfiedSecurity<<Routes<A> as ::honig::__private::Operations>::Value>>,
            Operation,
        >;
    }
}

/// Whether the description declares no error schema: a handler of the API then sends RFC 9457 problem details.
pub(crate) fn sends_problem(api: &Api) -> bool {
    !(api.http.operations.iter()).flat_map(|op| op.responses.iter()).any(|r| r.is_error() && !r.contents.is_empty())
}

/// Returns `impl ErrorBody` for each object or union that the JSON body of an error response declares: a handler
/// builds an `ApiError` from one of them. A twin is the type that it aliases.
fn error_bodies(api: &Api, space: &Space<'_>, twins: &std::collections::BTreeMap<usize, usize>) -> Vec<TokenStream> {
    let mut ids: Vec<TypeId> = (api.http.operations.iter())
        .flat_map(|op| op.responses.iter().filter(|r| r.is_error()))
        .flat_map(|r| r.contents.iter().filter(|c| c.kind == MediaKind::Json))
        .filter_map(|c| if let Ty::Named(id) = space.types.unalias(&c.ty) { Some(*id) } else { None })
        .map(|id| twins.get(&id.0).map_or(id, |first| TypeId(*first)))
        .filter(|id| matches!(space.types.get(*id).kind, Kind::Struct(_) | Kind::Union(_)))
        .collect();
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
    sec: &Securities,
    allow_unimplemented: bool,
    filled: bool,
    live: Option<&TokenStream>,
) -> Option<TokenStream> {
    let hooks: Vec<&Operation> = api.http.operations.iter().filter(|o| !is_path(o)).collect();
    (!hooks.is_empty()).then(|| {
        let methods = hooks.iter().map(|op| api_method(op, allow_unimplemented));
        let api_doc = api_doc(allow_unimplemented);
        let schemes = scheme_types(api, &hooks);
        let values = scheme_value_enum(api, &hooks, "SchemeValue", "Api");
        let value = value_type(api, &hooks, "SchemeValue");
        let error_response = error_response_method(&quote!(RejectedRequest), filled);
        let verify = verify_methods(api, &hooks, allow_unimplemented);
        let dispatch = verify_fn(api, &hooks, &quote!(&*self.api), &quote!(SchemeValue));
        let hook_enum = hook_variants(&hooks);
        let (found, pairs, arms) = hook_arms(&hook_enum);
        // The enum is in `operations.rs`, which client and server share.
        let operations = operation_impl(
            &ident("Operation"),
            &hooks,
            &[("Context", "Context"), ("RejectedRequest", "RejectedRequest")],
        );
        let webhook = webhook_enum(&hook_enum);
        let ops = hooks.iter().map(|op| server_op(api, sec, op));
        let op_call = op_call();
        let scopes = scope_imports(api, &hooks);
        let route = webhook_route(&found);
        let call = quote! {
            Box::pin(async move {
                let api = &*self.api;
                let uri = req.uri().clone();
                let raw_query = uri.query().unwrap_or_default();
                let routed = ::honig::__private::Routed { request: &mut req, captures: &[], raw_query };
                let error_renderer = call.error_renderer();
                let served = match (self.webhook, routed.request.method().as_str()) {
                    #(#arms)*
                    // `route` found the operation first.
                    _ => Ok(::honig::__private::new_response(::honig::http::StatusCode::NOT_FOUND)),
                };
                served.unwrap_or_else(|rejection| error_renderer(*rejection))
            })
        };
        let operations_impl = operations_impl(&value, &route, &dispatch, &call, live);
        // The webhook side under the names of the main side, in a module that says which side.
        quote! {
            pub mod webhooks {
            use super::super::operations as ops;
            use super::super::operations::WebhookOperation as Operation;
            use super::error_schema;
            use ::honig::ApiError;
            use std::future::Future;
            #scopes

            #api_doc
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

/// Returns the `use` of the scope enums that the `verify_` methods of `hooks` name: the webhook module imports them from
/// the operations module.
fn scope_imports(api: &Api, hooks: &[&Operation]) -> Option<TokenStream> {
    let scopes: Vec<_> =
        used_schemes(api, hooks).into_iter().filter_map(|(s, _)| super::security::scope_enum(api, s)).collect();
    (!scopes.is_empty()).then(|| quote!(use super::super::operations::{#(#scopes),*};))
}

/// Returns for each operation of `hooks` and its variant: the arm of `route` that finds it, its `(Webhook, method)` pair
/// and the arm of `call` that serves it.
fn hook_arms(hooks: &[(&Operation, proc_macro2::Ident)]) -> (Vec<TokenStream>, Vec<TokenStream>, Vec<TokenStream>) {
    let mut out = (vec![], vec![], vec![]);
    for (op, key) in hooks {
        let (method, v, f) = (lit(&op.method), operation_variant(op), snake_ident(&op.name));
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

/// Returns the handler of one operation: its `::honig::__private::OperationSpec` and what `::honig::__private::serve` calls to decode, run and encode
/// it. Does the server answer `Range` for `op`? Yes for a `GET` whose success response is binary. Not if it declares a
/// `206` (or `2XX`) or a `Range` parameter. Then its handler answers ranges itself.
fn serves_ranges(op: &Operation) -> bool {
    let own_206 = op.responses.iter().any(|r| {
        matches!(r.status, Status::Code(c) if c == StatusCode::PARTIAL_CONTENT) || r.status == Status::Range(2)
    });
    let own_range = op.params.iter().any(|p| p.location == Location::Header && p.wire.eq_ignore_ascii_case("range"));
    let binary =
        op.responses.iter().filter(|r| r.is_success()).flat_map(|r| &r.contents).any(|c| c.kind == MediaKind::Bytes);
    op.method == "GET" && binary && !own_206 && !own_range
}

/// Returns `security`, `decode_request` and `encode_response` of `op` for its module: who sent a request, the parameters
/// that the server received and the HTTP response that it sends.
pub(crate) fn server_codec(space: &Space<'_>, api: &Api, op: &Operation) -> TokenStream {
    let (m, bx) = (quote!(self), boxing(space, op));
    let decode = (!takes_nothing(op)).then(|| server_params(space, op, &m, &param_inputs(op), &bx));
    let encode = server_encode(space, op, &m, &bx);
    let security = (!op.security.is_empty()).then(|| security_of(api, op));
    quote!(#security #decode #encode)
}

pub(crate) fn server_op(api: &Api, sec: &Securities, op: &Operation) -> TokenStream {
    let m = op_path(op);
    let name = snake_ident(&op.name);
    let inputs = param_inputs(op);
    let security = sec.of(api, op);
    let op_name = lit(&snake(&op.name));
    let tr = ident("Api");
    let route_text = if op.path.is_empty() { hook_name(op) } else { op.path.clone() };
    let (method, route, span) = (lit(&op.method), lit(&route_text), lit(&format!("{} {route_text}", op.method)));
    let take = inputs.take;
    let info = op_static(op);
    let produces = crate::emit::rust::http::shared::produces(op).into_iter().map(|(m, _)| lit(m));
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
        .chain(take.then(|| quote!(takes_body: true,)))
        .chain((!produces.is_empty()).then(|| quote!(produces: &[#(#produces),*],)))
        .chain(ranges.then(|| quote!(ranges: true,)))
        .chain(error_media(op))
        .collect();
    let new = if op.path.is_empty() {
        quote!(::honig::__private::OperationSpec::new(#op_name, #method, #route, #span, error_schema))
    } else {
        quote!(::honig::op!(#m, error_schema))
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
