//! The WebSocket channels of the client: an `open_` method on `Client` per channel and the handle of the connection it
//! opens, with one method per request that waits for its reply.

use proc_macro2::TokenStream;
use quote::quote;

use crate::asyncapi::read::{Kind, Message};
use crate::asyncapi::ws::Socket;
use crate::emit::rust::asyncapi::ws::channels::{
    argument, client_asks, decode_path, encode_path, json, message_type, method, operation, schema_type, sides, wrap,
};
use crate::emit::rust::names::{pascal_with, snake_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{ident, lit};
use crate::ir::Api;
use crate::ir::names::Name;

/// Returns the `open_` methods of `Client`.
/// `requirements` are the `security` of each socket's handshake, as paths of its constants. `requests` are the argument
/// of each socket's `Params` and the statements that build `req`, its handshake, from it, as an operation's.
pub(crate) fn open_methods(
    api: &Api,
    requirements: &[TokenStream],
    requests: &[Option<(Option<TokenStream>, TokenStream)>],
) -> Option<TokenStream> {
    if api.messaging.sockets.is_empty() {
        return None;
    }
    let variants = crate::emit::rust::asyncapi::ws::channels::socket_variants(api);
    let sockets = api.messaging.sockets.iter().zip(requirements).zip(variants).zip(requests);
    let methods = sockets.filter_map(|(((channel, requirements), (variant, _)), request)| {
        let (arg, build) = request.as_ref()?;
        let method = ident(&snake_with(&Name::new("open"), &channel.key));
        let handle = handle(channel);
        let doc = format!(" Opens a connection to `{}`.", channel.address);
        let (signer, errors) = if channel.security.is_empty() {
            let errors = quote! {
                /// The parameters do not encode, the transport failed or the server did not accept the WebSocket.
            };
            (quote!(::honig::websocket::Signer::unsigned(req)), errors)
        } else {
            let signer = quote! {
                ::honig::websocket::Signer::signed(
                    req,
                    self.credentials.values.clone(),
                    #requirements,
                    Credentials::WITH,
                    ops::Operation::#variant,
                )
            };
            let missing = quote! {
                /// - [`::honig::ClientError::MissingCredentials`] when the client has the credentials of none of the
                ///   alternatives of its `security`.
                /// - The error of a token source, which each handshake asks again.
                /// - The parameters do not encode, the transport failed or the server did not accept the WebSocket.
            };
            (signer, missing)
        };
        Some(quote! {
            #[doc = #doc]
            ///
            /// # Errors
            #errors
            pub async fn #method(&self, #arg) -> Result<#handle, ::honig::ClientError> {
                let base_url = self.base_url.as_str();
                #build
                let session = ::honig::websocket::Session::open(self.transport.clone(), #signer, self.max_body_bytes);
                ::honig::__private::limited(self.max_pattern_time, session).await.map(#handle)
            }
        })
    });
    Some(quote!(impl Client { #(#methods)* }))
}

/// Returns the type of a connection of the client to `channel`: named as the server's state of a connection and the
/// operation of its handshake, `OrdersSocket`.
fn handle(channel: &Socket) -> proc_macro2::Ident {
    ident(&pascal_with(&Name::new(&channel.key), "Socket"))
}

/// Returns the handle of each channel's connections.
pub(crate) fn handles(api: &Api, space: &Space<'_>) -> TokenStream {
    let items = api.messaging.sockets.iter().map(|channel| {
        let role = channel.role;
        let (from_client, from_server) = sides(channel, role);
        let handle = handle(channel);
        let sent = message_type(channel, from_client, "ClientMessage", &quote!(types), &quote!(super::channels), space);
        let (received, decode, declared) = received(channel, from_server, space);
        let sends = from_client.iter().filter_map(|m| {
            let name = method(channel, m, true);
            let asked = channel.replies.iter().find(|r| r.request == m.schema && client_asks(role, r.asks));
            if let Some(request) =
                asked.and_then(|r| request_method(&name, m, from_server, &r.answers, declared.as_ref(), space))
            {
                return Some(request);
            }
            let (ty, arg) = (sent.as_ref()?, argument(m, &quote!(types), space));
            let (encode, value) = (
                encode_path(channel, from_client, "ClientMessage", &quote!(super::channels)),
                wrap(ty, from_client, m),
            );
            let doc = match operation(channel, m, true).and_then(|op| op.doc.as_deref()) {
                Some(doc) => format!(" {doc}"),
                None => format!(" Sends the message `{}`.", m.schema),
            };
            Some(quote! {
                #[doc = #doc]
                ///
                /// # Errors
                /// The message does not encode, or the connection is closed and does not open again.
                pub async fn #name(&mut self, message: #arg) -> Result<(), ::honig::ClientError> {
                    let frame = #encode(#value)
                        .map_err(|close| ::honig::ClientError::Encode(close.reason().to_owned()))?;
                    self.0.send(frame).await
                }
            })
        });
        let stream = received.as_ref().map(|ty| stream(&handle, ty, &decode));
        let recv = received.map(|ty| {
            quote! {
                /// Returns the next message that the server sends on its own, or `None` once the connection is closed
                /// and does not open again.
                ///
                /// # Errors
                /// The message is none that the server sends on its own, such as a reply that no request waits for, or
                /// the connection failed. Once each time the connection opens again `ClientError::Reconnected`: send
                /// again what the server lost with the old one.
                pub async fn recv(&mut self) -> Option<Result<#ty, ::honig::ClientError>> {
                    self.0.recv_as(#decode).await
                }
            }
        });
        let doc = format!(" A connection to `{}`, from [`Client`].", channel.address);
        quote! {
            #[doc = #doc]
            #[derive(Debug)]
            pub struct #handle(::honig::websocket::Session);

            impl #handle {
                #[must_use]
                pub fn max_retries(self, n: u32) -> Self {
                    Self(self.0.max_retries(n))
                }

                #[must_use]
                pub fn no_reconnect(self) -> Self {
                    Self(self.0.no_reconnect())
                }

                pub const fn set_keepalive(&mut self, keepalive: ::honig::websocket::Keepalive) {
                    self.0.set_keepalive(keepalive);
                }

                /// Closes the connection with `frame` and waits for the server's answer.
                ///
                /// # Errors
                /// The server broke the protocol or the connection failed before it answered.
                pub async fn close(self, frame: ::honig::websocket::CloseFrame) -> Result<(), ::honig::ClientError> {
                    self.0.close(frame).await
                }

                #recv
                #(#sends)*
            }

            #stream
        }
    });
    quote!(#(#items)*)
}

/// Returns what `recv` returns of the messages `from_server` of `channel`, the function that decodes it, and the one
/// that decodes it as that type: `Infallible` when every message only replies, so each arriving one fails to decode.
fn received(
    channel: &Socket,
    from_server: &[Message],
    space: &Space<'_>,
) -> (Option<TokenStream>, TokenStream, Option<TokenStream>) {
    match message_type(channel, from_server, "ServerMessage", &quote!(types), &quote!(super::channels), space) {
        _ if from_server.is_empty() => (None, TokenStream::new(), None),
        Some(ty) => {
            let decode = decode_path(channel, from_server, "ServerMessage");
            let declared = if json(from_server) { quote!(#decode::<#ty>) } else { decode.clone() };
            (Some(ty), decode, Some(declared))
        }
        None => {
            let decode = quote!(::honig::websocket::decode_none);
            (Some(quote!(::std::convert::Infallible)), decode.clone(), Some(decode))
        }
    }
}

/// Returns the `Stream` of the connection `handle`: each item is what its `recv` returns, a `ty` that `decode` decodes.
fn stream(handle: &proc_macro2::Ident, ty: &TokenStream, decode: &TokenStream) -> TokenStream {
    quote! {
        /// Each item of [`Self::recv`].
        impl ::honig::__private::Stream for #handle {
            type Item = Result<#ty, ::honig::ClientError>;

            fn poll_next(
                self: ::core::pin::Pin<&mut Self>,
                cx: &mut ::core::task::Context<'_>,
            ) -> ::core::task::Poll<Option<Self::Item>> {
                self.get_mut().0.poll_recv_as(cx, #decode)
            }
        }
    }
}

/// Returns the method `method` that sends the JSON request `asked` and waits for one of `answers`. `declared` decodes
/// any message of the server.
fn request_method(
    method: &proc_macro2::Ident,
    asked: &Message,
    from_server: &[Message],
    answers: &[String],
    declared: Option<&TokenStream>,
    space: &Space<'_>,
) -> Option<TokenStream> {
    let declared = declared?;
    let request = asked.schema.as_str();
    (asked.kind == Kind::Json).then_some(())?;
    let answered: Vec<&Message> = from_server.iter().filter(|m| answers.contains(&m.schema)).collect();
    if answered.is_empty() || answered.iter().any(|m| m.kind != Kind::Json) {
        return None;
    }
    let types = quote!(types);
    let ty = schema_type(request, &types, space)?;
    let reply = match answers {
        [one] => schema_type(one, &types, space)?,
        _ => schema_type(&format!("{request}Reply"), &types, space)?,
    };
    let at = |pointer: Option<&str>| match pointer {
        Some(p) => {
            let p = lit(p);
            quote!(Some(#p))
        }
        None => quote!(None),
    };
    let asks_at = at(asked.correlation.as_deref());
    let answers_at = at(answered.iter().find_map(|m| m.correlation.as_deref()));
    let matched = if asked.correlation.is_some() { " and carries its correlation ID" } else { "" };
    let doc =
        format!(" Sends `{request}` and returns its reply: the next message that is one of its answers{matched}.");
    Some(quote! {
        #[doc = #doc]
        ///
        /// # Errors
        /// The message does not encode, or the connection closed before the reply came.
        pub async fn #method(&mut self, message: #ty) -> Result<#reply, ::honig::ClientError> {
            self.0.request(&message, #asks_at, #answers_at, #declared).await
        }
    })
}
