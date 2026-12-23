//! `client.rs`: the client over a `Transport`.

pub(super) mod auth;
mod path;
mod responses;
mod stream;

pub(crate) use auth::*;
use path::{client_path, server_arg};
use responses::{client_response, sent_condition, sent_condition_guard};
pub(crate) use stream::only_sequence;
use stream::{stream_method, stream_target, streams_beside};

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::codec::encode_contents;
use super::paths::value_expr;
use super::security::Securities;
use super::shared::{
    Boxing, blob, boxing, is_path, op_path, operation_variant, ops_import, param_enc, query_media, spec_default,
    types_import,
};

use crate::emit::rust::names::snake_with;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, lit, mentions};
use crate::ir::messaging::Kind;

use crate::emit::rust::syntax::{pascal_ident, snake_ident};
use crate::ir::Api;
use crate::ir::http::{Location, Operation, Param, Status};
use crate::ir::media::MediaKind;
use crate::ir::names::Name;
use crate::ir::types::{Leaf, Ty};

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
    let types_import = types_import(uses_types(api));
    let ops_import = ops_import(uses_operations(api));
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

/// Returns whether the client refers to `operations.rs`: for an operation, its credentials, the parameters of a handshake
/// or the scopes of an `OAuth` helper.
fn uses_operations(api: &Api) -> bool {
    !api.http.operations.is_empty()
        || keeps_credentials(api)
        || api.http.handshakes.iter().any(|op| !op.params.is_empty())
        || api.schemes.iter().any(|s| accepts_scopes(api, s))
}

/// Do the client's methods spell out generated types? Methods that stream items and socket methods with JSON messages
/// do.
fn uses_types(api: &Api) -> bool {
    let streams = api.http.operations.iter().filter(|op| is_path(op)).filter_map(stream_target);
    let mut socket_messages = api.messaging.sockets.iter().flat_map(|c| [&c.sends, &c.receives]).flatten();
    streams.map(|(_, item, _)| item).any(|item| mentions(item).0) || socket_messages.any(|m| m.kind == Kind::Json)
}

/// Returns the methods that `Client`, or `WebhookClient` for `hooks`, has beside the one that each operation is named
/// after.
pub(crate) fn own_methods(api: &Api, hooks: bool) -> Vec<String> {
    let mut own = ["new", "max_pattern_time", "max_body_bytes"].map(String::from).to_vec();
    own.extend(setter_names(api));
    if hooks {
        return own;
    }
    let ops = || api.http.operations.iter().filter(|op| is_path(op));
    own.extend(ops().any(calls).then(|| "call".to_owned()));
    own.extend(ops().filter(|op| streams_beside(op)).map(|op| snake_with(&op.name, "stream")));
    own.extend(api.messaging.sockets.iter().map(|socket| snake_with(&Name::new("open"), &socket.key)));
    own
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

/// Returns whether `op` gets `encode_request` and `decode_response` in its module: a path operation whose request
/// body cannot stream. A body of bytes or of items may be a stream, which a request of `Bytes` cannot carry.
pub(crate) fn has_codec(op: &Operation) -> bool {
    is_path(op) && op.body.as_ref().is_none_or(|b| b.contents.iter().all(|c| !blob(c) && !c.streams()))
}

/// Returns the argument of a client method or of `encode_request` that carries the parameters of `op`: none for an
/// operation without parameters, a body or a media type to choose.
fn params_arg(op: &Operation) -> Option<TokenStream> {
    let m = op_path(op);
    (!op.params.is_empty() || op.body.is_some() || op.chooses_media())
        .then(|| quote!(p: impl ::honig::__private::IntoArg<'_, #m::Params>,))
}

/// Returns the statements that build `req` for `op` without its credentials, and the argument of a webhook's URL.
/// `in_ops`: they are in the module of the operation, which imports `types` itself. `signed`: the credentials go
/// into `req` after them.
fn build_request(space: &Space<'_>, op: &Operation, in_ops: bool, signed: bool) -> (Option<TokenStream>, TokenStream) {
    let m = if in_ops { quote!(self) } else { op_path(op) };
    let bx = boxing(space, op);
    let chooses = op.chooses_media();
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
        let produces = op.produces();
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
                values.iter().map(|(v, a)| quote!(#m::MediaType::#v => ::honig::http::HeaderValue::from_static(#a),));
            Some(quote!(req.headers_mut().append(::honig::http::header::ACCEPT, match p.media_type { #(#arms)* });))
        } else {
            let arms = values.iter().map(|(v, a)| quote!(#m::MediaType::#v => #a,));
            Some(
                quote!(::honig::__private::Message::set_header(&mut req, "Accept", match p.media_type { #(#arms)* })?;),
            )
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
    let changed = signed || accept.is_some() || !headers_and_body.is_empty();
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
    let arg = (!op.params.is_empty() || op.body.is_some() || op.chooses_media())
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
    let success: Vec<&str> = op.produces().into_iter().map(|(m, _)| m).collect();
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
