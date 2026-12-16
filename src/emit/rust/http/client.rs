//! `client.rs`: the client over a `Transport`.

pub(super) mod auth;

pub(crate) use auth::*;

use honig::http::StatusCode;
use proc_macro2::{Literal, TokenStream, TokenTree};
use quote::{format_ident, quote};

use super::codec::{Decode, Held};
use super::codec::{Generality, decode_body, decode_contents, encode_contents, media_rank};
use super::paths::{path_param, template, value_expr};
use super::security::Securities;
use super::shared::{Boxing, VariantShape, explode_of, operation_variant};
use super::shared::{blob, boxing, is_path, op_path, param_enc, shape, status_code, variant_shape, wrap};
use super::shared::{chooses_media, collapses, ops_import, produces, spec_default, status_enum, types_import};
use super::shared::{query_media, status_check, status_pattern, status_value};
use crate::emit::rust::names::{pascal_with, snake_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, lit, mentions, ty};
use crate::emit::rust::syntax::{holds, names_ident};
use crate::emit::rust::syntax::{pascal_ident, snake_ident};
use crate::ir::Api;
use crate::ir::http::{HeaderCodec, Location, Operation, Param, Resp, ResponseHeader, Status};
use crate::ir::media::MediaKind;
use crate::ir::types::{JsonKind, Leaf, Ty};

/// Returns whether `Client` keeps `Credentials`: its path operations or the handshakes of its sockets use them, and
/// the setters write them.
pub(crate) fn keeps_credentials(api: &Api) -> bool {
    api.http.operations.iter().any(is_path) || api.messaging.sockets.iter().any(|s| !s.security.is_empty())
}

/// Returns `client.rs` for the operations of `api`. A binary calls part of the client.
pub(crate) fn client(api: &Api, space: &Space<'_>, opts: &crate::emit::Options) -> TokenStream {
    let binary = opts.rust.binary;
    let called = |op: &&Operation| is_path(op);
    let sec = Securities::new(api);
    let ops = api.http.operations.iter().filter(called).map(|op| client_op(space, api, &sec, op));
    let op_enum = quote!(ops::Operation);
    let own_setters = credential_setters(api, &op_enum, &quote!(self.values));
    let sends = api.http.operations.iter().any(|op| called(&op));
    let oauth = oauth_module(api);
    let webhook_client = webhook_client(space, api, &sec);
    let client_debug = debug_without_credentials("Client", true);
    let limit_setters = limit_setters();
    let header = binary
        .then(|| quote!(#![allow(dead_code, reason = "a binary calls part of the client: its setters may go unused")]));
    // A client of a description without path operations sends nothing: it has no credentials to set.
    let (credentials, no_credentials, setters, credentials_type) = if keeps_credentials(api) {
        (
            quote!(pub(super) credentials: Credentials,),
            quote!(credentials: Credentials::new(),),
            credential_setters(api, &op_enum, &quote!(self.credentials.values)),
            Some(credentials_type(&op_enum, &setter_table(api, "Client"), sends, &own_setters)),
        )
    } else {
        (TokenStream::new(), TokenStream::new(), vec![], None)
    };
    // Methods that stream items spell out their item type.
    let uses_types =
        api.http.operations.iter().filter(called).filter_map(stream_target).any(|(_, item, _)| mentions(item).0);
    let types_import = types_import(uses_types || !api.messaging.sockets.is_empty());
    let ops_import = ops_import(api);
    let call = api.http.operations.iter().filter(called).any(calls).then(call_method);
    let requests: Vec<_> = api
        .messaging
        .sockets
        .iter()
        .map(|s| {
            let op = crate::emit::rust::asyncapi::ws::channels::handshake(api, s)?;
            Some((params_arg(op), build_request(space, op, false, false).1))
        })
        .collect();
    let (sockets, handles) = (
        crate::emit::rust::asyncapi::ws::client::open_methods(api, &sec.handshakes(api), &requests),
        crate::emit::rust::asyncapi::ws::client::handles(api, space),
    );
    quote! {
        #header
        #ops_import
        #types_import

        #[derive(Clone)]
        pub struct Client {
            pub(super) base_url: String,
            pub(super) transport: ::honig::__private::BoxTransport,
            pub(super) max_pattern_time: Option<::std::time::Duration>,
            pub(super) max_body_bytes: usize,
            #credentials
        }

        #client_debug

        impl Client {
            pub fn new(
                base_url: impl Into<String>,
                transport: impl ::honig::Transport,
            ) -> Result<Self, ::honig::ClientError> {
                Ok(Self {
                    base_url: ::honig::__private::base_url(base_url)?,
                    transport: ::honig::__private::BoxTransport::new(transport),
                    max_pattern_time: None,
                    max_body_bytes: ::honig::__private::BODY_LIMIT,
                    #no_credentials
                })
            }

            #limit_setters

            #(#setters)*
        }

        impl Client {
            #call
            #(#ops)*
        }

        #credentials_type

        #oauth

        #webhook_client

        #sockets
        #handles
    }
}

/// Returns whether the method of `op` is a [`call_method`] call: its codec does the whole request, with no condition to
/// check and no stream.
fn calls(op: &Operation) -> bool {
    has_codec(op) && sent_condition(op).is_none() && !only_sequence(op)
}

/// Returns `Client::call`: what each method of an operation with a codec does around its `encode_request` and
/// `decode_response`.
fn call_method() -> TokenStream {
    quote! {
        async fn call<R>(
            &self,
            security: &[&[::honig::__private::Requirement]],
            operation: ops::Operation,
            encode: impl FnOnce(&Credentials) -> Result<::honig::http::Request<::honig::Bytes>, ::honig::ClientError>,
            decode: fn(::honig::http::Response<::honig::Bytes>) -> Result<R, ::honig::ClientError>,
        ) -> Result<R, ::honig::ClientError> {
            let credentials = self.credentials.resolve(security, operation).await?;
            let mut req = encode(&credentials)?.map(::honig::Body::new);
            ::honig::__private::propagate_trace(&mut req);
            let resp = ::honig::send(&self.transport, req, self.max_body_bytes).await?;
            ::honig::__private::limited(self.max_pattern_time, async { decode(resp.map(|body| body.into_parts().0)) })
                .await
        }
    }
}

/// Returns the body of the method of `op` that [`calls`]: its `encode_request` and `decode_response` passed to
/// `Client::call`. `params`: the method has the argument `p`.
fn call_body(
    op: &Operation,
    m: &TokenStream,
    params: bool,
    security: &TokenStream,
    operation: &TokenStream,
) -> TokenStream {
    let server = (op.servers.len() > 1).then(|| quote!(server,));
    let p = params.then(|| quote!(p,));
    quote! {
        let encode = |credentials: &Credentials| #m::encode_request(&self.base_url, #server #p credentials);
        self.call(#security, #operation, encode, #m::decode_response).await
    }
}

/// Returns the setters of the limits of a client: the time that each `pattern` match may take, and the bytes of a
/// response that it reads into memory.
fn limit_setters() -> TokenStream {
    quote! {
        #[must_use]
        pub const fn max_pattern_time(mut self, limit: ::std::time::Duration) -> Self {
            self.max_pattern_time = Some(limit);
            self
        }

        #[must_use]
        pub const fn max_body_bytes(mut self, limit: usize) -> Self {
            self.max_body_bytes = limit;
            self
        }
    }
}

/// Returns `Credentials`: the credentials of a client by scheme, with a setter per scheme. `encode_request` of each
/// operation reads them, and `Client` stores into one.
/// `sends`: the client sends operations, which ask its sources. A client of sockets alone signs each handshake itself.
fn credentials_type(op_enum: &TokenStream, with: &TokenStream, sends: bool, setters: &[TokenStream]) -> TokenStream {
    let resolve = sends.then(|| {
        quote! {
            pub(super) async fn resolve(
                &self,
                requirements: &[&[::honig::__private::Requirement]],
                operation: #op_enum,
            ) -> Result<std::borrow::Cow<'_, Self>, ::honig::ClientError> {
                Ok(match ::honig::__private::resolve_auth(&self.values, requirements, Self::WITH, operation).await? {
                    std::borrow::Cow::Borrowed(_) => std::borrow::Cow::Borrowed(self),
                    std::borrow::Cow::Owned(values) => std::borrow::Cow::Owned(Self { values }),
                })
            }
        }
    });
    quote! {
        #[derive(Clone, Default)]
        pub struct Credentials {
            pub(super) values: ::honig::__private::Credentials<#op_enum>,
        }

        impl std::fmt::Debug for Credentials {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("Credentials").finish_non_exhaustive()
            }
        }

        impl ::honig::__private::ClientCredentials for Credentials {
            type Operation = #op_enum;

            fn values(&self) -> &::honig::__private::Credentials<#op_enum> {
                &self.values
            }

            fn with(&self) -> &'static [(&'static str, &'static str)] {
                Self::WITH
            }
        }

        impl Credentials {
            #[must_use]
            pub fn new() -> Self {
                Self::default()
            }

            #with

            #resolve

            #(#setters)*
        }
    }
}

/// Returns the `Debug` of a client named `name`: not its credentials, which a log line would leak.
/// `base`: it has a base URL.
fn debug_without_credentials(name: &str, base: bool) -> TokenStream {
    let (ident, name) = (format_ident!("{name}"), lit(name));
    let base = base.then(|| quote!(.field("base_url", &self.base_url)));
    quote! {
        impl std::fmt::Debug for #ident {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(#name) #base .field("transport", &self.transport).finish_non_exhaustive()
            }
        }
    }
}

/// Emits `WebhookClient`, which sends webhooks and callbacks if the API declares any.
pub(crate) fn webhook_client(space: &Space<'_>, api: &Api, sec: &Securities) -> Option<TokenStream> {
    let hooks: Vec<TokenStream> =
        api.http.operations.iter().filter(|o| !is_path(o)).map(|op| client_op(space, api, sec, op)).collect();
    let setters = credential_setters(api, &quote!(ops::WebhookOperation), &quote!(self.credentials));
    let with = setter_table(api, "WebhookClient");
    let debug = debug_without_credentials("WebhookClient", false);
    let limit_setters = limit_setters();
    (!hooks.is_empty()).then(|| {
        quote! {
            #[derive(Clone)]
            pub struct WebhookClient {
                pub(super) transport: ::honig::__private::BoxTransport,
                pub(super) max_pattern_time: Option<::std::time::Duration>,
                pub(super) max_body_bytes: usize,
                pub(super) credentials: ::honig::__private::Credentials<ops::WebhookOperation>,
            }

            #debug

            impl WebhookClient {
                pub fn new(transport: impl ::honig::Transport) -> Self {
                    Self {
                        transport: ::honig::__private::BoxTransport::new(transport),
                        max_pattern_time: None,
                        max_body_bytes: ::honig::__private::BODY_LIMIT,
                        credentials: ::honig::__private::Credentials::new(),
                    }
                }

                #limit_setters

                #with
                #(#setters)*
            }

            impl WebhookClient {
                #(#hooks)*
            }
        }
    })
}

/// Returns `server: <op>::Server,`: the argument that picks one of several servers of an operation.
fn server_arg(op: &Operation, m: &TokenStream) -> Option<TokenStream> {
    (op.servers.len() > 1).then(|| quote!(server: #m::Server,))
}

pub(crate) fn client_path(op: &Operation, m: &TokenStream) -> (Option<TokenStream>, TokenStream) {
    let hook = !is_path(op);
    let mut pieces = template(&op.path).into_iter().peekable();
    // Without servers of its own the operation goes to `base_url`: the path starts with it, so `new_request` parses
    // the whole target once. A leading literal otherwise starts the string, and not an empty `String` plus `push_str`.
    let start = if op.servers.is_empty() && !hook {
        quote!(String::from(base_url))
    } else {
        match pieces.next_if(Result::is_ok) {
            Some(Ok(l)) => {
                let l = lit(&l);
                quote!(String::from(#l))
            }
            _ => quote!(String::new()),
        }
    };
    let path: Vec<TokenStream> = pieces
        .map(|piece| match piece {
            Ok(l) if l.chars().count() == 1 => {
                let c = Literal::character(l.chars().next().unwrap_or('/'));
                quote!(path.push(#c);)
            }
            Ok(l) => {
                let l = lit(&l);
                quote!(path.push_str(#l);)
            }
            Err(name) => match path_param(op, &name) {
                Some(p) => {
                    let (wire, v, e) = (lit(&p.wire), value_expr(p), param_enc(p));
                    quote!(path.push_str(&::honig::__private::encode_path(#wire, &#v, #e)?);)
                }
                None => {
                    let l = lit(&format!("{{{name}}}"));
                    quote!(path.push_str(#l);)
                }
            },
        })
        .collect();
    if hook {
        (Some(quote!(url: &str,)), quote!(let path = url.to_owned();))
    } else {
        // Operation or path-level `servers`: this operation goes there. Of several, the caller picks one.
        let init = if path.is_empty() { quote!(let path = #start;) } else { quote!(let mut path = #start;) };
        match op.servers.len() {
            0 => (None, quote!(#init #(#path)*)),
            1 => (
                None,
                quote!(#init #(#path)* let (path, climb) = ::honig::__private::operation_path(#m::SERVERS, path);),
            ),
            _ => (
                server_arg(op, m),
                quote!(#init #(#path)* let (path, climb) = ::honig::__private::operation_path(&[server.url()], path);),
            ),
        }
    }
}

/// Returns whether `op` gets `encode_request` and `decode_response` in its module: a path operation whose request
/// body cannot stream. A body of bytes or of items may be a stream, which a request of `Bytes` cannot carry.
pub(crate) fn has_codec(op: &Operation) -> bool {
    is_path(op) && op.body.as_ref().is_none_or(|b| b.contents.iter().all(|c| !blob(c) && !c.streams()))
}

/// Returns the argument of a client method or of `encode_request` that carries the parameters of `op`: none for an
/// operation without parameters, a body or a media type to choose.
fn params_arg(op: &Operation) -> Option<TokenStream> {
    let m = op_path(op);
    (!op.params.is_empty() || op.body.is_some() || chooses_media(op))
        .then(|| quote!(p: impl ::honig::__private::IntoArg<'_, #m::Params>,))
}

/// Returns the statements that build `req` for `op` without its credentials, and the argument of a webhook's URL.
/// `in_ops`: they are in the module of the operation, which imports `types` itself. `signed`: the credentials go
/// into `req` after them.
fn build_request(space: &Space<'_>, op: &Operation, in_ops: bool, signed: bool) -> (Option<TokenStream>, TokenStream) {
    let m = if in_ops { quote!(self) } else { op_path(op) };
    let bx = boxing(space, op);
    let chooses = chooses_media(op);
    let (url_arg, path) = client_path(op, &m);
    let query_decl = if op.params.iter().any(|p| matches!(p.location, Location::Query | Location::QueryString)) {
        quote!(let mut query: Vec<String> = Vec::new();)
    } else {
        quote!(let query = Vec::new();)
    };
    let query = op.params.iter().filter_map(|p| match p.location {
        Location::Query => Some(query_param(space, p, in_ops)),
        Location::QueryString => {
            let (v, media) = (value_expr(p), query_media(p));
            Some(quote!(::honig::__private::encode_querystring(&mut query, &#v, #media);))
        }
        Location::Path | Location::Header | Location::Cookie | Location::Part => None,
    });
    let method = lit(op.method.as_str());
    let headers_and_body = client_headers_and_body(space, op, &m, &bx);
    let accept = if chooses {
        // The success media type asked for, the other success media types at a lower weight and then the own media
        // types of the error responses. A server whose answer depends on the resource (a tile that is PNG or
        // protobuf) then answers one the client decodes and not `406`.
        let produces = produces(op);
        let errors: String = other_media(op).iter().map(|m| format!(", {m}")).collect();
        let values: Vec<_> = produces
            .iter()
            .map(|(chosen, v)| {
                let others: String =
                    produces.iter().filter(|(o, _)| o != chosen).map(|(o, _)| format!(", {o};q=0.9")).collect();
                (pascal_ident(v), format!("{chosen}{others}{errors}"))
            })
            .collect();
        if values.iter().all(|(_, a)| static_header(a)) {
            let arms =
                values.iter().map(|(v, a)| quote!(#m::Media::#v => ::honig::http::HeaderValue::from_static(#a),));
            Some(quote!(req.headers_mut().append(::honig::http::header::ACCEPT, match p.media { #(#arms)* });))
        } else {
            let arms = values.iter().map(|(v, a)| quote!(#m::Media::#v => #a,));
            Some(quote!(::honig::__private::Message::set_header(&mut req, "Accept", match p.media { #(#arms)* })?;))
        }
    } else {
        accept(op).map(|a| {
            if static_header(&a) {
                quote!(req.headers_mut().append(
                    ::honig::http::header::ACCEPT,
                    ::honig::http::HeaderValue::from_static(#a),
                );)
            } else {
                quote!(::honig::__private::Message::set_header(&mut req, "Accept", #a)?;)
            }
        })
    };
    let take = params_arg(op).is_some().then(|| take_params(op));
    let keyed =
        op.params.iter().any(|p| p.location == Location::Header && p.location.same_name(&p.wire, "Idempotency-Key"));
    let keyed = keyed.then(|| quote!(req.extensions_mut().insert(::honig::__private::DeclaresIdempotencyKey);));
    let changed = signed || keyed.is_some() || accept.is_some() || !headers_and_body.is_empty();
    let req = if changed { quote!(mut req) } else { quote!(req) };
    let build = quote! {
        #take
        #path
        #query_decl
        #(#query)*
        let #req = ::honig::__private::new_request(#method, path, query)?;
        #keyed
        #accept
        #headers_and_body
    };
    (url_arg, build)
}

/// Returns the call that puts `base_url` before the path of `op` when the operation has servers of its own. Without
/// them the path already starts with it (see [`client_path`]).
fn at_base(op: &Operation) -> Option<TokenStream> {
    (!op.servers.is_empty()).then(|| quote!(::honig::__private::at_base(&mut req, base_url, climb)?;))
}

/// Whether `value` is a header value that `HeaderValue::from_static` accepts: visible ASCII, spaces and tabs. Any other
/// value goes through `set_header`, which refuses it when the request is built.
fn static_header(value: &str) -> bool {
    value.bytes().all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
}

/// Returns `encode_request` and `decode_response` of `op` for its module when it [`has_codec`]: the request that the
/// client sends, built without a transport, and the response that it decodes from a whole body. A sequence that only
/// streams has no `decode_response`.
pub(crate) fn client_codec(space: &Space<'_>, api: &Api, op: &Operation) -> Option<TokenStream> {
    if !has_codec(op) {
        return None;
    }
    let sec = Securities::new(api);
    let security = sec.within(api, op, &quote!(super));
    let (m, bx) = (quote!(self), boxing(space, op));
    let server = server_arg(op, &m);
    let arg = (!op.params.is_empty() || op.body.is_some() || chooses_media(op))
        .then(|| quote!(p: impl ::honig::__private::IntoArg<'p, #m::Params>,));
    let lifetime = arg.is_some().then(|| quote!(<'p>));
    let (_, build) = build_request(space, op, true, true);
    let at_base = at_base(op);
    let response = client_response(space, op, &m, &bx, &[], false);
    let decode = (!only_sequence(op)).then(|| {
        quote! {
            pub fn decode_response(
                resp: ::honig::http::Response<::honig::Bytes>,
            ) -> Result<#m::Response, ::honig::ClientError> {
                #response
            }
        }
    });
    Some(quote! {
        pub fn encode_request #lifetime (
            base_url: &str,
            #server
            #arg
            credentials: &impl ::honig::__private::ClientCredentials,
        ) -> Result<::honig::http::Request<::honig::Bytes>, ::honig::ClientError> {
            #build
            ::honig::__private::apply_auth(&mut req, credentials.values(), #security, credentials.with())?;
            #at_base
            Ok(req.map(|body| body.into_parts().0))
        }

        #decode
    })
}

pub(crate) fn client_op(space: &Space<'_>, api: &Api, sec: &Securities, op: &Operation) -> TokenStream {
    let hook = !is_path(op);
    let m = op_path(op);
    let response_ty = quote!(#m::Response);
    let name = snake_ident(&op.name);
    let bx = boxing(space, op);
    let doc = doc_opt(op.doc.as_deref());
    let deprecated = op.deprecated.then(|| quote!(#[deprecated]));
    let arg = params_arg(op);
    let security = sec.of(api, op);
    let respond = |skip: &[Status]| client_response(space, op, &m, &bx, skip, true);
    let (enum_name, variant) = (if hook { quote!(WebhookOperation) } else { quote!(Operation) }, operation_variant(op));
    let operation = quote!(ops::#enum_name::#variant);
    let codec = !hook && has_codec(op);
    let (url_arg, build) = build_request(space, op, false, true);
    let conditional = sent_condition(op);
    let prelude = if codec {
        let server = (op.servers.len() > 1).then(|| quote!(server,));
        let p = arg.is_some().then(|| quote!(p,));
        quote! {
            let credentials = self.credentials.resolve(#security, #operation).await?;
            let mut req = #m::encode_request(&self.base_url, #server #p &credentials)?.map(::honig::Body::new);
            ::honig::__private::propagate_trace(&mut req);
            #conditional
        }
    } else if hook {
        quote! {
            #build
            let credentials =
                ::honig::__private::resolve_auth(&self.credentials, #security, Self::WITH, #operation).await?;
            ::honig::__private::apply_auth(&mut req, &credentials, #security, Self::WITH)?;
            ::honig::__private::propagate_trace(&mut req);
            #conditional
        }
    } else {
        let at_base = at_base(op);
        quote! {
            let base_url = self.base_url.as_str();
            #build
            let credentials = self.credentials.resolve(#security, #operation).await?;
            ::honig::__private::apply_auth(&mut req, &credentials.values, #security, Credentials::WITH)?;
            #at_base
            ::honig::__private::propagate_trace(&mut req);
            #conditional
        }
    };
    let stream = (!hook).then(|| stream_method(space, op, arg.as_ref(), &prelude, &respond)).flatten();
    // A sequence has only the method that streams: one that waits for the whole body never returns on a feed.
    let sequence = stream.is_some() && only_sequence(op);
    let finish = if codec {
        // A `304` answers only a request with a condition: `decode_response` cannot see the request.
        let guard = sent_condition_guard(op);
        quote! {
            #guard
            #m::decode_response(resp.map(|body| body.into_parts().0))
        }
    } else {
        respond(&[])
    };
    let body = if !hook && calls(op) {
        call_body(op, &m, arg.is_some(), &security, &operation)
    } else {
        quote! {
            #prelude
            let resp = ::honig::send(&self.transport, req, self.max_body_bytes).await?;
            ::honig::__private::limited(self.max_pattern_time, async { #finish }).await
        }
    };
    let whole = (!sequence).then(|| {
        quote! {
            #doc
            #deprecated
            pub async fn #name(&self, #url_arg #arg) -> Result<#response_ty, ::honig::ClientError> {
                #body
            }
        }
    });
    quote! {
        #whole
        #stream
    }
}

/// Encodes query parameter `p` into `query`. A parameter at its `default` means the same left out, and some servers
/// refuse it anyway, so it stays out. A float is at its default when its bits are: a value computed another way is
/// sent.
fn query_param(space: &Space<'_>, p: &Param, in_ops: bool) -> TokenStream {
    let (wire, v, e) = (lit(&p.wire), value_expr(p), param_enc(p));
    let encode = quote!(::honig::__private::encode_query(&mut query, #wire, &#v, #e)?;);
    let float = matches!(space.types.unalias(&p.ty), Ty::Leaf(Leaf::F32 | Leaf::F64));
    spec_default(space, p).map_or_else(
        || encode.clone(),
        |d| {
            // An enum default spells out its type, `types::Kind::User`. The client module does not import `types`.
            let d = if mentions(&p.ty).0 && !in_ops { quote!({ use super::types; #d }) } else { d };
            let differs = if float { quote!(#v.to_bits() != default.to_bits()) } else { quote!(#v != default) };
            quote! {
                let default = #d;
                if #differs {
                    #encode
                }
            }
        },
    )
}

/// The media types of the other responses of an operation (errors, redirects) that its success responses do not use.
fn other_media(op: &Operation) -> Vec<&str> {
    let success: Vec<&str> = produces(op).into_iter().map(|(m, _)| m).collect();
    let mut out: Vec<&str> = vec![];
    for c in op.responses.iter().flat_map(|r| &r.contents) {
        if !success.contains(&c.media.as_str()) && !out.contains(&c.media.as_str()) {
            out.push(&c.media);
        }
    }
    out
}

fn accept(op: &Operation) -> Option<String> {
    let mut media: Vec<&str> = vec![];
    for c in op.responses.iter().flat_map(|r| &r.contents) {
        if !media.contains(&c.media.as_str()) {
            media.push(&c.media);
        }
    }
    (!media.is_empty()).then(|| media.join(", "))
}

/// (response index, item type and per sequential media type: content index, media, its kind, framing).
pub(crate) type StreamTarget<'a> = (usize, &'a Ty, Vec<(usize, &'a str, MediaKind, TokenStream)>);

/// Returns the success response that a method yields item by item. That is its index, the item
/// type and per sequential media type (content index, media, its kind, framing).
/// Every sequential media type must carry the same item type.
pub(crate) fn stream_target(op: &Operation) -> Option<StreamTarget<'_>> {
    let (ri, r) = op.responses.iter().enumerate().find(|(_, r)| r.is_success())?;
    let mut item: Option<&Ty> = None;
    let mut seq = vec![];
    for (ci, c) in r.contents.iter().enumerate() {
        let framing = match c.kind {
            MediaKind::JsonLines => {
                quote!(::honig::ItemStream::new(Some(status), body, ::honig::Framing::JsonLines))
            }
            MediaKind::JsonSeq => quote!(::honig::ItemStream::new(Some(status), body, ::honig::Framing::JsonSeq)),
            MediaKind::Sse => quote!(::honig::ItemStream::new(Some(status), body, ::honig::Framing::Sse).reconnecting(
                self.transport.clone(),
                again,
                declared
            )),
            // An `itemSchema` part list (3.2 "Streaming Multipart" and byte ranges). Its boundary is in `media`.
            MediaKind::MultipartMixed => {
                quote!(::honig::ItemStream::multipart(Some(status), body, &media))
            }
            MediaKind::Json
            | MediaKind::Linkset
            | MediaKind::Text
            | MediaKind::Bytes
            | MediaKind::Form
            | MediaKind::Multipart
            | MediaKind::Xml => continue,
        };
        let Ty::Vec(t) = &c.ty else { continue };
        if item.is_some_and(|i| i != t.as_ref()) {
            return None;
        }
        item = Some(t);
        seq.push((ci, c.media.as_str(), c.kind, framing));
    }
    Some((ri, item?, seq))
}

/// Returns the method that streams a success response of a sequential media type (`itemSchema`): `<op>` when the
/// response is a sequence in every media type, so the operation has no other method, else `<op>_stream`. Items are
/// decoded as they arrive and not as one `Vec`. `respond` decodes a whole response except
/// for the statuses that it is given.
pub(crate) fn stream_method(
    space: &Space<'_>,
    op: &Operation,
    arg: Option<&TokenStream>,
    prelude: &TokenStream,
    respond: &dyn Fn(&[Status]) -> TokenStream,
) -> Option<TokenStream> {
    let Some((ri, item, seq)) = stream_target(op) else { return blob_stream_method(op, arg, prelude, respond) };
    // Each item has the text of its library formats checked before the library parses it, as on the server.
    let multipart = seq.iter().any(|(_, _, kind, _)| *kind == MediaKind::MultipartMixed);
    let validated = holds(space, item).filter(|_| !multipart).map(|h| quote!(.validated::<#h>()));
    // `minItems`, `maxItems` and `uniqueItems` of the sequence apply to the items as they arrive.
    let limits = op.responses[ri].contents.iter().find(|c| c.kind.is_sequence()).map(|c| c.item_limits);
    let validated = match limits.and_then(super::codec::item_limits) {
        Some(l) => Some(quote!(#validated.limited(#l))),
        None => validated,
    };
    let item = ty(space, item, true);
    // The response's `Content-Type` picks the framing; the first one otherwise.
    // Media types sharing a framing share a branch.
    let mut groups: Vec<(MediaKind, TokenStream, Vec<Literal>, Generality)> = vec![];
    for (_, media, key, f) in &seq {
        let key = *key;
        match groups.iter_mut().find(|(k, ..)| *k == key) {
            Some((_, _, ms, rank)) => {
                ms.push(lit(media));
                *rank = (*rank).min(media_rank(media));
            }
            None => groups.push((key, f.clone(), vec![lit(media)], media_rank(media))),
        }
    }
    let fallback = groups.first().map(|(_, f, ..)| f.clone())?;
    // Most specific media type first as in `decode_contents`. The first group
    // is also the fallback. It needs no check of its own when it comes last.
    let mut checked: Vec<_> = groups.iter().enumerate().collect();
    checked.sort_by_key(|(_, g)| g.3);
    if checked.last().is_some_and(|(i, _)| *i == 0) {
        checked.pop();
    }
    // One `else if` chain (clippy `collapsible_else_if`).
    let branches =
        checked.iter().map(|(_, (_, f, ms, _))| quote!(if #(::honig::__private::media_matches(&ct, #ms))||* { #f }));
    let framing = if checked.is_empty() { fallback } else { quote!(#(#branches)else* else { #fallback }) };
    let framing =
        quote!((#framing) #validated .max_pattern_time(self.max_pattern_time).max_item_bytes(self.max_body_bytes));
    let ct = (groups.len() > 1).then(|| quote!(let ct = ::honig::__private::Message::content_type(&resp).to_owned();));
    let media = multipart.then(|| quote!(let media = ::honig::__private::Message::content_type(&resp).to_owned();));
    let all_media = seq.iter().map(|(_, m, ..)| lit(m));
    // An event stream reconnects with the request that it sent. It is kept before the send.
    let m = op_path(op);
    let again = seq.iter().any(|(_, _, kind, _)| *kind == MediaKind::Sse).then(|| resend(&m));
    let status = op.responses[ri].status;
    let response = respond(&[status]);
    let server = server_arg(op, &m);
    let f = if only_sequence(op) { snake_ident(&op.name) } else { format_ident!("{}", snake_with(&op.name, "stream")) };
    // A success response is never `default`, so it has a check.
    let streams = status_check(status, &quote!(resp.status()))?;
    let doc = doc_opt(op.doc.as_deref());
    let deprecated = op.deprecated.then(|| quote!(#[deprecated]));
    // An event stream that reconnects keeps a clone of the transport.
    // The streamed status returned already: the rest of the body decodes every other.
    let other = other_statuses(&m);
    Some(quote! {
        #doc
        #deprecated
        pub async fn #f(
            &self,
            #server #arg
        ) -> Result<::honig::Streamed<::honig::ItemStream<#item>, #m::Response>, ::honig::ClientError> {
            #prelude
            // Decodes an answer that is not the stream whole, as the operation's response.
            let limit = self.max_pattern_time;
            let decode =
                move |resp: ::honig::Response| ::honig::__private::limited(limit, async move { #response });
            #again
            let resp = ::honig::__private::send_streaming(&self.transport, req).await?;
            let status = resp.status().as_u16();
            if #streams {
                ::honig::__private::check_response_media(
                    resp.status(),
                    ::honig::__private::Message::content_type(&resp),
                    None,
                    &[#(#all_media),*],
                )?;
                #ct
                #media
                let body = resp.into_body().into_stream();
                return Ok(::honig::Streamed::Stream(#framing));
            }
            #other
        }
    })
}

/// Returns whether the streamed success response of `op` is a sequence in every media type that it declares.
pub(crate) fn only_sequence(op: &Operation) -> bool {
    stream_target(op).is_some_and(|(ri, _, seq)| seq.len() == op.responses[ri].contents.len())
}

/// Returns what an event stream keeps to reconnect: the request to send again, and `declared`, which decodes an answer
/// that is not the stream as the operation's response. So a declared error stays typed.
fn resend(m: &TokenStream) -> TokenStream {
    quote! {
        let again = ::honig::__private::resendable(&req);
        let declared = move |resp| -> ::honig::Pending<'static, Option<::honig::ClientError>> {
            Box::pin(async move {
                match decode(resp).await {
                    Ok(r) => #m::Response::into_result(r).err().map(Into::into),
                    Err(e) => Some(e),
                }
            })
        };
    }
}

/// Returns the answer of a streaming method to a status that it does not stream. The body is collected whole and
/// `decode` decodes it into the operation's `Response`. So a declared error arrives typed and an undeclared status is
/// still an error.
fn other_statuses(m: &TokenStream) -> TokenStream {
    quote! {
        let (head, body) = resp.into_parts();
        let body = body.collect_within(self.max_body_bytes).await?;
        let resp = ::honig::Response::from_parts(head, ::honig::Body::new(body));
        let other: Result<#m::Response, ::honig::ClientError> = decode(resp).await;
        Ok(::honig::Streamed::Whole(other?))
    }
}

/// Returns `<op>_stream` for binary success responses: the operation's own `Response`, with the `Blob` of such a
/// status still arriving, for downloads too large to keep in memory. Every success status whose body is binary streams
/// (a `200` and a `206` for a range). Any other status is read whole and decoded as `<op>` decodes it.
pub(crate) fn blob_stream_method(
    op: &Operation,
    arg: Option<&TokenStream>,
    prelude: &TokenStream,
    respond: &dyn Fn(&[Status]) -> TokenStream,
) -> Option<TokenStream> {
    let streamed: Vec<u16> = op
        .responses
        .iter()
        .filter(|r| r.is_success() && !r.contents.is_empty() && r.contents.iter().all(blob))
        .filter_map(|r| match r.status {
            Status::Code(c) => Some(c),
            Status::Range(_) | Status::Default => None,
        })
        .collect();
    let server = server_arg(op, &op_path(op));
    // The first success response decides as before. A JSON `200` next to a binary `206` has no stream method.
    let first = op.responses.iter().find(|r| r.is_success())?;
    if !matches!(first.status, Status::Code(c) if streamed.contains(&c)) {
        return None;
    }
    let (m, f) = (op_path(op), format_ident!("{}", snake_with(&op.name, "stream")));
    let doc = doc_opt(op.doc.as_deref());
    let deprecated = op.deprecated.then(|| quote!(#[deprecated]));
    let codes = streamed.iter().map(|c| status_pattern(Status::Code(*c)));
    let response = respond(&[]);
    Some(quote! {
        #doc
        #deprecated
        pub async fn #f(&self, #server #arg) -> Result<#m::Response, ::honig::ClientError> {
            #prelude
            let resp = ::honig::__private::send_streaming(&self.transport, req).await?;
            let resp = if matches!(resp.status(), #(#codes)|*) {
                resp
            } else {
                let (head, body) = resp.into_parts();
                ::honig::Response::from_parts(head, ::honig::Body::new(body.collect_within(self.max_body_bytes).await?))
            };
            ::honig::__private::limited(self.max_pattern_time, async { #response }).await
        }
    })
}

/// Returns whether the client only borrows the request body. Then it can encode it from borrowed parameters. Bytes,
/// text and streamed items move into the request. Borrowed parameters are cloned for them as the caller would have
/// done.
fn reads_body(op: &Operation) -> bool {
    op.body.as_ref().is_none_or(|b| {
        b.contents.iter().all(|c| match c.kind {
            MediaKind::Json
            | MediaKind::Linkset
            | MediaKind::Xml
            | MediaKind::Form
            | MediaKind::Multipart
            | MediaKind::MultipartMixed => true,
            MediaKind::JsonLines | MediaKind::JsonSeq | MediaKind::Sse => !c.streams(),
            MediaKind::Text | MediaKind::Bytes => false,
        })
    })
}

/// Returns the parameters as the method body uses them. They are borrowed when it only borrows them. Otherwise owned
/// (cloned if lent).
fn take_params(op: &Operation) -> TokenStream {
    if reads_body(op) {
        quote!(let p = ::honig::__private::IntoArg::into_arg(p);)
    } else {
        quote!(let p = ::honig::__private::IntoArg::into_arg(p).into_owned();)
    }
}

/// Returns headers, cookies and the request body.
pub(crate) fn client_headers_and_body(space: &Space<'_>, op: &Operation, m: &TokenStream, bx: &Boxing) -> TokenStream {
    let headers = op.params.iter().filter(|p| p.location == Location::Header).map(|p| {
        let (v, e, wire) = (value_expr(p), param_enc(p), lit(&p.wire));
        quote!(if let Some(h) = ::honig::__private::encode_header(&#v, #e)? { ::honig::__private::Message::set_header(&mut req, #wire, h)?; })
    });
    let cookie_params: Vec<&Param> = op.params.iter().filter(|p| p.location == Location::Cookie).collect();
    let cookies = (!cookie_params.is_empty()).then(|| {
        let each = cookie_params.iter().map(|p| {
            let (wire, v, e) = (lit(&p.wire), value_expr(p), param_enc(p));
            quote!(::honig::__private::encode_cookie(&mut cookies, #wire, &#v, #e)?;)
        });
        quote! {
            let mut cookies: Vec<String> = Vec::new();
            #(#each)*
            ::honig::__private::set_cookies(&mut req, cookies)?;
        }
    });
    let part_params: Vec<&Param> = op.params.iter().filter(|p| p.location == Location::Part).collect();
    let has_parts = !part_params.is_empty();
    // Part headers are encoded before the body moves out of `p`.
    let parts = has_parts.then(|| {
        let each = part_params.iter().map(|p| {
            let (v, e, wire) = (value_expr(p), param_enc(p), lit(&p.wire));
            let part = lit(p.part.as_deref().unwrap_or_default());
            quote!(if let Some(h) = ::honig::__private::encode_header(&#v, #e)? { parts.push((#part, #wire, h)); })
        });
        quote! {
            let mut parts: Vec<(&str, &str, String)> = Vec::new();
            #(#each)*
        }
    });
    let borrowed = reads_body(op);
    let body = op.body.as_ref().map(|b| {
        let enum_path = quote!(#m::Body);
        let target = quote!(req);
        let (plan, contents) = (&bx.body_enum, &b.contents);
        match (b.required, borrowed) {
            (true, true) => {
                encode_contents(space, &target, &quote!(&p.body), contents, (&enum_path, plan), has_parts, true)
            }
            (true, false) => {
                encode_contents(space, &target, &quote!(p.body), contents, (&enum_path, plan), has_parts, false)
            }
            (false, borrowed) => {
                let enc =
                    encode_contents(space, &target, &quote!(body), contents, (&enum_path, plan), has_parts, borrowed);
                let opt = if borrowed { quote!(&p.body) } else { quote!(p.body) };
                quote!(if let Some(body) = #opt { #enc })
            }
        }
    });
    quote! { #(#headers)* #cookies #parts #body }
}

/// Emits the check that a body decodes as a type its status declares: the response must say it is one.
fn media_check(r: &Resp) -> Option<TokenStream> {
    let media = r.contents.iter().map(|c| lit(&c.media));
    (!r.contents.is_empty()).then(|| quote!(::honig::__private::check_media_of(&head, &body, &[#(#media),*])?;))
}

/// Matches the status and decode the documented response. The statuses in `skip` are left out: a streaming method
/// returned them already.
pub(crate) fn client_response(
    space: &Space<'_>,
    op: &Operation,
    op_mod: &TokenStream,
    bx: &Boxing,
    skip: &[Status],
    guarded: bool,
) -> TokenStream {
    let guard = guarded.then(|| not_modified_guard(op)).flatten();
    let kept: Vec<(usize, &Resp)> =
        op.responses.iter().enumerate().filter(|(_, r)| !skip.contains(&r.status)).collect();
    // The response in parts: its head and its bytes. A body that a transport received whole is not copied. A binary
    // body keeps what is still to come: `<op>_stream` leaves it unread.
    let streams = kept.iter().any(|(_, r)| r.contents.iter().any(blob));
    let rest = if streams { quote!(stream) } else { quote!(_) };
    let parts = quote!(let (head, body, #rest) = ::honig::__private::response_parts(resp););
    let unexpected = quote!(::honig::__private::unexpected_status(head, body));
    if kept.is_empty() {
        return quote! { #parts #guard #unexpected };
    }
    let arms: Vec<(&Resp, TokenStream, TokenStream)> = kept
        .iter()
        .map(|&(i, r)| {
            let (pat, e) = response_arm(space, op_mod, bx, i, r);
            (r, pat, e)
        })
        .collect();
    // The content type is read where a response chooses by it.
    let ct = arms
        .iter()
        .any(|(_, _, e)| names_ident(e, "ct"))
        .then(|| quote!(let ct = ::honig::__private::content_type_of(&head.headers);));
    // A lone `default` matches every status: no match.
    if let [(r, _, only)] = arms.as_slice()
        && r.status == Status::Default
    {
        // A response with neither a body nor headers decodes only its status, and only as the variant's field.
        return quote! { #parts #guard let status = head.status.as_u16(); #ct #only };
    }
    let dispatch = dispatch(&arms, ct.as_ref(), &unexpected);
    quote! { #parts #guard #dispatch }
}

/// Returns the match arm of response `i` with its status pattern and the expression that decodes it.
fn response_arm(
    space: &Space<'_>,
    op_mod: &TokenStream,
    bx: &Boxing,
    i: usize,
    r: &Resp,
) -> (TokenStream, TokenStream) {
    let pat = status_pattern(r.status);
    let variant = pascal_ident(&r.variant);
    let enum_path = {
        let e = format_ident!("{}", pascal_with(&r.variant, "Body"));
        quote!(#op_mod::#e)
    };
    let decode = Decode {
        status: Some(quote!(status)),
        ct: quote!(ct),
        body: quote!(body),
        q: quote!(?),
        held: if r.headers.is_empty() { Held::Moved } else { Held::Borrowed },
        stream: r.contents.iter().any(blob).then(|| quote!(stream)),
    };
    // A body of one type in every media type decodes into it whichever arrived.
    let collapsed = collapses(space, r);
    let plan = if collapsed { vec![false; r.contents.len()] } else { bx.resp_enums[i].clone() };
    let path = (!collapsed).then_some(&enum_path);
    let decoded = || wrap(bx.resp[i], decode_contents(space, &r.contents, &plan, path, &decode));
    let check = media_check(r);
    match variant_shape(r) {
        VariantShape::Unit => (pat, quote!(Ok(#op_mod::Response::#variant))),
        VariantShape::Tuple => {
            // One fallible body that is not boxed maps straight into its variant.
            if let ([c], false) = (r.contents.as_slice(), bx.resp[i])
                && let (e, true) = decode_body(space, c, &decode)
            {
                return (pat, quote!({ #check #e.map(#op_mod::Response::#variant) }));
            }
            let e = decoded();
            (pat, quote!({ #check Ok(#op_mod::Response::#variant(#e)) }))
        }
        VariantShape::Struct => {
            let typed = status_code(r).is_none().then(|| {
                let e = status_enum(r);
                quote! {
                    let Ok(typed) = #op_mod::#e::try_from(status) else {
                        return ::honig::__private::unexpected_status(head, body);
                    };
                }
            });
            let status = typed.is_some().then(|| quote!(status: typed,));
            let body = (!r.contents.is_empty()).then(|| {
                let e = decoded();
                quote!(body: #e,)
            });
            let headers = r.headers.iter().map(|h| header_field(space, h));
            (pat, quote!({ #typed #check Ok(#op_mod::Response::#variant { #status #body #(#headers)* }) }))
        }
    }
}

/// Returns the field of the response header `h` in the response that a client decodes, from `head` and `status`.
fn header_field(space: &Space<'_>, h: &ResponseHeader) -> TokenStream {
    let (n, wire, s) = (snake_ident(&h.name), lit(&h.wire), shape(space, &h.ty));
    let at = lit(&format!("/header/{}", crate::json::escape_token(&h.wire)));
    let failed = quote!(|e| ::honig::__private::header_error(head.status, &body, e));
    if super::shared::set_cookie(space, h) {
        // A browser hides the header: then it is there, hidden, and only absent elsewhere.
        let lines = quote!(::honig::__private::set_cookie(&head.headers, &head.extensions));
        if matches!(h.ty, Ty::Option(_)) {
            return quote!(#n: #lines,);
        }
        let missing = lit(&format!("/header/{}: is required", &*h.wire));
        return quote! {
            #n: #lines.ok_or_else(|| ::honig::__private::header_error(head.status, &body, #missing))?,
        };
    }
    let raw = if h.wire == "set-cookie" {
        let shape =
            if matches!(space.kind_of(h.ty.non_null()), JsonKind::Array) { quote!(Array) } else { quote!(Primitive) };
        quote!(::honig::__private::header_lines(&head.headers, #wire, ::honig::__private::Shape::#shape))
    } else {
        match h.codec {
            HeaderCodec::Json => {
                quote!(::honig::__private::first_header(&head.headers, #wire).as_deref().map(::honig::__private::json_header))
            }
            HeaderCodec::Linkset => {
                quote!(::honig::__private::linkset_header(::honig::__private::joined_header(&head.headers, #wire).as_deref()))
            }
            HeaderCodec::Simple { explode } => {
                let explode = explode_of(explode);
                quote!(::honig::__private::decode_header(::honig::__private::joined_header(&head.headers, #wire).as_deref(), #at, ::honig::__private::Style::Simple, #s, #explode).map_err(#failed)?)
            }
        }
    };
    // A library type has the text of its format checked first, as in a request.
    let checked = crate::emit::rust::http::codec::validated_map(space, &h.ty);
    let from = if h.codec == HeaderCodec::Json {
        quote!(::honig::__private::from_json_param)
    } else {
        quote!(::honig::__private::from_param)
    };
    quote! {
        #n: #from(#raw, #at) #checked
            .map_err(#failed)?,
    }
}

/// Returns the refusal of a `304` to a request that sent none of the conditions of `op`, after [`sent_condition`]:
/// only `If-None-Match` and `If-Modified-Since` ask for one (RFC 9110 section 15.4.5). `None` when `op` has none or
/// always sends one.
fn not_modified_guard(op: &Operation) -> Option<TokenStream> {
    let conditions: Vec<&Param> = op.params.iter().filter(|p| p.is_condition()).collect();
    if conditions.is_empty() || conditions.iter().any(|p| !matches!(p.ty, Ty::Option(_))) {
        return None;
    }
    let not_modified = status_value(StatusCode::NOT_MODIFIED.as_u16());
    Some(quote!(if head.status == #not_modified && !conditional {
        return ::honig::__private::unexpected_status(head, body);
    }))
}

/// Returns `let conditional = ...;`: whether `req` carries one of the conditions of `op`. `None` when `op` has no
/// optional condition, as [`not_modified_guard`].
fn sent_condition(op: &Operation) -> Option<TokenStream> {
    not_modified_guard(op)?;
    let wires = op.params.iter().filter(|p| p.is_condition()).map(|p| lit(&p.wire));
    Some(quote!(let conditional = #(req.headers().contains_key(#wires))||*;))
}

/// Returns the error for a `304` to a request without a condition, after [`sent_condition`].
fn sent_condition_guard(op: &Operation) -> Option<TokenStream> {
    not_modified_guard(op)?;
    let not_modified = status_value(StatusCode::NOT_MODIFIED.as_u16());
    Some(quote! {
        if !conditional && resp.status() == #not_modified {
            let (head, body) = resp.into_parts();
            return ::honig::__private::unexpected_status(head, body.into_parts().0);
        }
    })
}

/// Does `tokens` read the local `status`: the word, but not a field (`head.status`) nor a field name (`status: ..`)?
fn reads_status(tokens: &TokenStream) -> bool {
    let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
    tokens.iter().enumerate().any(|(i, t)| match t {
        TokenTree::Ident(word) if word == "status" => {
            let field = i.checked_sub(1).and_then(|b| tokens.get(b)).is_some_and(|b| is_punct(b, '.'));
            let named = tokens.get(i + 1).is_some_and(|a| is_punct(a, ':'))
                && !tokens.get(i + 2).is_some_and(|a| is_punct(a, ':'));
            !field && !named
        }
        TokenTree::Group(g) => reads_status(&g.stream()),
        TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

/// Is `t` the punctuation `c`?
fn is_punct(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}

/// Returns the status match: an `if` for one status and the rest unexpected (clippy `single_match_else`).
fn dispatch(
    arms: &[(&Resp, TokenStream, TokenStream)],
    ct: Option<&TokenStream>,
    unexpected: &TokenStream,
) -> TokenStream {
    // The one specific status and what every other status gets. That is the arm of `default` or else an error.
    let specific: Vec<&(&Resp, TokenStream, TokenStream)> =
        arms.iter().filter(|(r, ..)| r.status != Status::Default).collect();
    let otherwise = arms.iter().find(|(r, ..)| r.status == Status::Default).map(|(_, _, e)| e);
    let has_default = otherwise.is_some();
    let reads = arms.iter().any(|(_, _, e)| reads_status(e)) || reads_status(unexpected);
    let status = reads.then(|| quote!(let status = head.status.as_u16();));
    if let [(r, _, only)] = specific.as_slice() {
        let otherwise = otherwise.unwrap_or(unexpected);
        if let Some(cond) = status_check(r.status, &quote!(head.status)) {
            return quote! { #status #ct if #cond { #only } else { #otherwise } };
        }
    }
    let arms = arms.iter().map(|(_, pat, e)| quote!(#pat => #e,));
    let unexpected = (!has_default).then(|| quote!(_ => #unexpected,));
    quote! {
        #status
        #ct
        match head.status {
            #(#arms)*
            #unexpected
        }
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::reads_status;

    /// The local `status` is read as a word or a path, in a group too, but not as a field or a field name.
    #[test]
    fn status_is_read_as_a_word_and_not_as_a_field() {
        assert!(reads_status(&quote!(check(status))));
        assert!(reads_status(&quote!(total + status)));
        assert!(reads_status(&quote!(status::OK)));
        assert!(!reads_status(&quote!(head.status)));
        assert!(!reads_status(&quote!(Head { status: 1 })));
        assert!(!reads_status(&quote!(code status: 1)));
        assert!(!reads_status(&quote!(a::status: 1)));
    }
}
