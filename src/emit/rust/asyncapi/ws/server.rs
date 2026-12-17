//! The WebSocket channels of the server: per channel, the state of a connection, its handshake method and one method
//! per message on `Api`, the sender of what it pushes and the loop that runs one connection.

use proc_macro2::TokenStream;
use quote::quote;

use crate::asyncapi::read::Message;
use crate::asyncapi::ws::Socket;
use std::collections::BTreeSet;

use crate::emit::rust::asyncapi::ws::channels::{
    argument, client_asks, decode_path, encode_path, json, json_type, message_type, method, method_wire, operation,
    sides, wrap,
};
use crate::emit::rust::names::{pascal_with, snake_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{ident, lit, pascal_ident, snake_ident, type_ident};
use crate::ir::Api;
use crate::ir::names::{Name, unique_sorted};
use crate::ir::types::{Kind as TypeKind, Ty};
use crate::json::Member;

/// Returns the pointers of the correlation IDs of `messages`, each once.
fn correlations(messages: &[Message]) -> Vec<&str> {
    let mut pointers: Vec<&str> = messages.iter().filter_map(|m| m.correlation.as_deref()).collect();
    pointers.sort_unstable();
    pointers.dedup();
    pointers
}

/// Returns the type of the `req` of the handshake method of `channel`, with the module of `operations` from where it
/// is named: `Request<Self>`, without `Self` when its handshake asks for no `security`.
fn request_ty(channel: &Socket, operations: &TokenStream) -> TokenStream {
    let module = ident(&snake_with(&Name::new(&channel.key), "socket"));
    if channel.security.is_empty() {
        quote!(#operations::#module::Request)
    } else {
        quote!(#operations::#module::Request<Self>)
    }
}

/// The method on `Api` of a message that the server of a socket receives.
struct Handler<'a> {
    /// The message.
    message: &'a Message,
    /// What its operation names it.
    base: Name,
    /// Its name on `Api`: `base`, numbered when another method of `Api` has that name.
    name: Name,
}

/// Returns the method on `Api` of each message that the server of each socket receives, by socket and in the order of
/// its messages. A method that another method of `Api` would share a name with is numbered, in the sorted order of
/// what the methods are named after, so a reorder of the description changes no name.
fn handlers(api: &Api) -> Vec<Vec<Handler<'_>>> {
    let mut taken: BTreeSet<String> = api.http.all().map(|op| op.name.key()).collect();
    taken.insert(Name::new("error_response").key());
    taken.extend(api.schemes.iter().map(|s| Name::new("verify").and(&Name::new(&s.name)).key()));
    let found: Vec<(usize, &Message, String)> = api
        .messaging
        .sockets
        .iter()
        .enumerate()
        .flat_map(|(i, channel)| {
            let (from_client, _) = sides(channel, channel.role);
            from_client.iter().map(move |m| (i, m, method_wire(channel, m, true)))
        })
        .collect();
    let group = found.iter().map(|(_, _, wire)| (Name::new(wire), (wire.len(), wire.clone()))).collect();
    let names = unique_sorted(group, &mut taken);
    let mut sockets: Vec<Vec<Handler<'_>>> = api.messaging.sockets.iter().map(|_| vec![]).collect();
    for ((i, message, wire), name) in found.into_iter().zip(names) {
        if let Some(handlers) = sockets.get_mut(i) {
            handlers.push(Handler { message, base: Name::new(&wire), name });
        }
    }
    sockets
}

/// Returns a warning at each message whose method on `Api` is numbered: another method of `Api` has its name.
pub(crate) fn numbered_handlers(api: &Api) -> Vec<crate::diag::Diagnostic> {
    handlers(api)
        .into_iter()
        .flatten()
        .filter(|h| h.name.key() != h.base.key())
        .map(|h| {
            let message = format!(
                "the method of this message on `Api` is `{}`: another method of `Api` is `{}`. Give its operation a \
                 distinct key",
                h.name.snake(),
                h.base.snake()
            );
            let mut warning = crate::diag::Diagnostic::warning(h.message.pointer.clone(), message);
            warning.file.clone_from(&h.message.file);
            warning
        })
        .collect()
}

/// Returns the items of `Api` for the channels: the state of each channel's connections, its handshake method and one
/// method per message that its server receives.
pub(crate) fn api_items(api: &Api, space: &Space<'_>) -> TokenStream {
    let items = api.messaging.sockets.iter().zip(handlers(api)).map(|(channel, handlers)| {
        let name = Name::new(&channel.key);
        let socket = ident(&pascal_with(&name, "Socket"));
        let method = ident(&snake_with(&name, "socket"));
        let doc = format!(" Accepts or refuses a connection to `{}`: `req` is its handshake.", channel.address);
        let state =
            format!(" The state of one connection to `{}`, from `{method}`: `()` when it needs none.", channel.address);
        let req = request_ty(channel, &quote!(super::operations));
        let receivers = handlers.iter().map(|h| {
            let m = h.message;
            let handler = snake_ident(&h.name);
            let arg = argument(m, &quote!(super::types), space);
            let returns = outcome(channel, m, &quote!(super), space);
            let doc = match operation(channel, m, true).and_then(|op| op.doc.as_deref()) {
                Some(doc) => format!(" {doc}"),
                None => format!(" Answers the message `{}`.", m.schema),
            };
            quote! {
                #[doc = #doc]
                ///
                /// `socket` is the state of the connection. An error closes the connection with its code.
                fn #handler(&self, socket: &mut Self::#socket, message: #arg) -> impl Future<Output = #returns> + Send;
            }
        });
        quote! {
            #[doc = #state]
            type #socket: Send + 'static;

            #[doc = #doc]
            fn #method(&self, req: #req) -> impl Future<Output = Result<Self::#socket, ApiError>> + Send;

            #(#receivers)*
        }
    });
    quote!(#(#items)*)
}

/// Returns the scaffold of the channels: the items of `impl api::Api` for each, a connection without state and one
/// `todo!()` per message that it receives.
#[cfg(feature = "scaffold")]
pub(crate) fn scaffold(api: &Api, space: &Space<'_>) -> Vec<TokenStream> {
    let module = quote!(api);
    api.messaging
        .sockets
        .iter()
        .zip(handlers(api))
        .map(|(channel, handlers)| {
            let name = Name::new(&channel.key);
            let socket = ident(&pascal_with(&name, "Socket"));
            let accept = ident(&snake_with(&name, "socket"));
            let req = request_ty(channel, &quote!(ops));
            let methods = handlers.iter().map(|h| {
                let (handler, arg) = (snake_ident(&h.name), argument(h.message, &quote!(#module::types), space));
                let returns = outcome(channel, h.message, &module, space);
                quote! {
                    async fn #handler(&self, _socket: &mut (), message: #arg) -> #returns {
                        todo!()
                    }
                }
            });
            quote! {
                type #socket = ();

                async fn #accept(&self, _req: #req) -> Result<(), api::ApiError> {
                    Ok(())
                }

                #(#methods)*
            }
        })
        .collect()
}

/// Returns the connection loop of each channel.
pub(crate) fn channel_items(api: &Api, space: &Space<'_>) -> TokenStream {
    let items = api
        .messaging
        .sockets
        .iter()
        .zip(handlers(api))
        .map(|(channel, handlers)| session_fn(channel, &handlers, space));
    quote!(#(#items)*)
}

/// Returns the schemas of the messages that answer `message`.
fn answers<'a>(channel: &'a Socket, message: &Message) -> &'a [String] {
    channel
        .replies
        .iter()
        .find(|r| r.request == message.schema && client_asks(channel.role, r.asks))
        .map_or(&[], |r| r.answers.as_slice())
}

/// Returns what the method of `message` returns: its reply, or how it closes the connection. A method with a reply may
/// send it before the close frame.
fn outcome(channel: &Socket, message: &Message, module: &TokenStream, space: &Space<'_>) -> TokenStream {
    if answers(channel, message).is_empty() {
        return quote!(Result<(), ::honig::websocket::CloseFrame>);
    }
    let reply = reply_type(channel, message, module, space);
    quote!(Result<#reply, ::honig::websocket::Close<#reply>>)
}

/// Returns what the method of `message` answers with, in a file that refers to the generated module as `module`: `()`
/// when nothing answers it.
fn reply_type(channel: &Socket, message: &Message, module: &TokenStream, space: &Space<'_>) -> TokenStream {
    let (_, from_server) = sides(channel, channel.role);
    let types = quote!(#module::types);
    match answers(channel, message) {
        [] => quote!(()),
        _ if !json(from_server) => {
            let channels = quote!(#module::channels);
            message_type(channel, from_server, "ServerMessage", &types, &channels, space).unwrap_or_else(|| quote!(()))
        }
        [one] => json_type(one, &types, space),
        _ => json_type(&format!("{}Reply", message.schema), &types, space),
    }
}

/// Returns how the loop takes a decoded message of the client apart: the value to match and the pattern of each
/// message, or `None` when the client sends one kind of message, which needs no match.
fn patterns(channel: &Socket, space: &Space<'_>) -> Option<(TokenStream, Vec<(String, TokenStream)>)> {
    let (from_client, _) = sides(channel, channel.role);
    if !json(from_client) {
        let ty = ident(&pascal_with(&Name::new(&channel.key), "ClientMessage"));
        let arms = from_client.iter().map(|m| {
            let variant = pascal_ident(&Name::new(&m.schema));
            (m.schema.clone(), quote!(super::channels::#ty::#variant(message)))
        });
        return Some((quote!(message), arms.collect()));
    }
    let defs = &space.types.defs;
    let name = format!("{}ClientMessage", channel.key);
    let def = defs
        .iter()
        .find(|d| d.pointer.as_ref().and_then(|p| p.component_key(Member::Schemas)) == Some(name.clone()))?;
    let (scrutinee, union_def) = if let TypeKind::Checked(checked) = &def.kind {
        let Ty::Named(id) = &checked.base else { return None };
        (quote!(message.into_inner()), defs.get(id.index())?)
    } else {
        (quote!(message), def)
    };
    let TypeKind::Union(union) = &union_def.kind else { return None };
    let ty = type_ident(&union_def.name);
    let arms = union.variants.iter().filter_map(|v| {
        let Ty::Named(id) = &v.ty else { return None };
        let schema = defs.get(id.index())?.pointer.as_ref()?.component_key(Member::Schemas)?;
        let variant = pascal_ident(&v.name);
        Some((schema, quote!(super::types::#ty::#variant(message))))
    });
    Some((scrutinee, arms.collect()))
}

/// Returns the loop that runs one connection of `channel`: it calls the method of `handlers` of each message with the
/// state of the connection.
fn session_fn(channel: &Socket, handlers: &[Handler<'_>], space: &Space<'_>) -> TokenStream {
    let name = Name::new(&channel.key);
    let (session, socket) = (ident(&snake_with(&name, "session")), ident(&pascal_with(&name, "Socket")));
    let (from_client, from_server) = sides(channel, channel.role);
    let reply_at = correlations(from_server).first().copied();
    let replies = from_client.iter().any(|m| !answers(channel, m).is_empty());
    let correlated = replies && json(from_client) && json(from_server) && reply_at.is_some();
    let (decoded, decode, encode) = if correlated {
        let at = correlations(from_client).into_iter().map(lit);
        (
            quote!((message, id)),
            quote!(::honig::websocket::decode_correlated(&message, &[#(#at),*])),
            quote!(|reply| ::honig::websocket::encode_correlated(&reply, #reply_at, id)),
        )
    } else {
        let decode = decode_path(channel, from_client, "ClientMessage");
        let encode = encode_path(channel, from_server, "ServerMessage", &quote!(super::channels));
        (quote!(message), quote!(#decode(message)), encode)
    };
    let call = |m: &Message| {
        let handler = handlers.iter().find(|h| h.message == m).map(|h| snake_ident(&h.name));
        if answers(channel, m).is_empty() {
            quote!(api.#handler(&mut connection, message).await.map(|()| None).map_err(::honig::websocket::Close::from))
        } else {
            quote! {{
                let encode = #encode;
                match api.#handler(&mut connection, message).await {
                    Ok(reply) => encode(reply).map(Some).map_err(::honig::websocket::Close::from),
                    Err(close) => Err(close.encode(encode)),
                }
            }}
        }
    };
    let dispatch = match patterns(channel, space) {
        Some((scrutinee, arms)) => {
            let arms = from_client.iter().filter_map(|m| {
                let (_, pattern) = arms.iter().find(|(schema, _)| schema == &m.schema)?;
                let call = call(m);
                Some(quote!(#pattern => #call,))
            });
            quote!(match #scrutinee { #(#arms)* })
        }
        None => match from_client {
            [only] => call(only),
            _ => quote!(Ok(None)),
        },
    };
    // The connection lives as long as the socket, also when nothing calls it.
    let (api, connection) = if from_client.is_empty() {
        (quote!(_api), quote!(_connection))
    } else {
        (quote!(api), quote!(mut connection))
    };
    let body = if from_client.is_empty() {
        quote!(while socket.recv().await.is_some() {})
    } else {
        receive_loop(&decoded, &decode, &dispatch)
    };
    quote! {
        async fn #session<A: Api>(
            #api: std::sync::Arc<A>,
            #connection: A::#socket,
            mut socket: ::honig::websocket::Socket,
        ) {
            #body
        }
    }
}

/// Returns the loop that decodes each message with `decode` into `decoded` and sends the answer of `dispatch`.
fn receive_loop(decoded: &TokenStream, decode: &TokenStream, dispatch: &TokenStream) -> TokenStream {
    quote! {
            while let Some(Ok(message)) = socket.recv().await {
                let #decoded = match #decode {
                    Ok(decoded) => decoded,
                    Err(close) => {
                        socket.close(close).await;
                        return;
                    }
                };
                let answered: Result<
                    Option<::honig::websocket::Message>,
                    ::honig::websocket::Close<::honig::websocket::Message>,
                > = #dispatch;
                match answered {
                    Ok(Some(frame)) => {
                        if socket.send(frame).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(close) => {
                        if let Some(reply) = close.reply {
                            let _sent = socket.send(reply).await;
                        }
                        socket.close(close.frame).await;
                        return;
                    }
                }
            }
    }
}

/// Returns the `Sender` of the handshake module of `channel`, in that module: what sends the messages that the server
/// sends on its own. `None` when it sends none. `imports_types` says whether that module imports `types`.
pub(crate) fn handshake_sender(channel: &Socket, space: &Space<'_>, imports_types: bool) -> Option<TokenStream> {
    let pushes = pushes(channel);
    let (_, from_server) = sides(channel, channel.role);
    let types = if imports_types { quote!(types) } else { quote!(super::super::types) };
    let channels = quote!(super::super::channels);
    let ty =
        message_type(channel, from_server, "ServerMessage", &types, &channels, space).filter(|_| !pushes.is_empty())?;
    let encode = encode_path(channel, from_server, "ServerMessage", &channels);
    let pushers = pushes.iter().map(|m| {
        let (name, arg, value) = (method(channel, m, false), argument(m, &types, space), wrap(&ty, from_server, m));
        let doc = match operation(channel, m, false).and_then(|op| op.doc.as_deref()) {
            Some(doc) => format!(" {doc}"),
            None => format!(" Sends the message `{}`.", m.schema),
        };
        quote! {
            #[doc = #doc]
            ///
            /// # Errors
            /// The connection is closed, or the message does not encode.
            pub async fn #name(&self, message: #arg) -> Result<(), ::honig::websocket::SocketError> {
                let frame = #encode(#value)
                    .map_err(|close| ::honig::websocket::SocketError::Transport(close.reason().to_owned()))?;
                self.0.send(frame).await
            }
        }
    });
    let doc = format!(
        " Sends messages to the client of a connection to `{}`, from the handshake on: a message sent before the \
         connection opens waits for it.",
        channel.address
    );
    Some(quote! {
        #[doc = #doc]
        #[derive(Debug, Clone)]
        pub struct Sender(pub(crate) ::honig::websocket::Sender);

        impl Sender {
            #(#pushers)*

            /// Returns whether every send fails: the connection ended, or a close frame went out.
            #[must_use]
            pub fn is_closed(&self) -> bool {
                self.0.is_closed()
            }

            /// Closes the connection with `frame`, such as when the server goes away. Every send after it fails.
            ///
            /// # Errors
            /// The connection is gone.
            pub async fn close(&self, frame: ::honig::websocket::CloseFrame)
                -> Result<(), ::honig::websocket::SocketError> {
                self.0.close(frame).await
            }
        }

        impl ::honig::websocket::ChannelSender for Sender {
            fn socket_sender(&self) -> &::honig::websocket::Sender {
                &self.0
            }
        }
    })
}

/// Returns the messages that the server of `channel` sends on its own, through its sender. A message that only answers
/// a request is no operation of the server's: only its reply sends it.
pub(crate) fn pushes(channel: &Socket) -> Vec<&Message> {
    let (_, from_server) = sides(channel, channel.role);
    from_server.iter().filter(|m| operation(channel, m, false).is_some()).collect()
}

/// Returns the function of each socket that `dispatch` serves a request routed to its address with: it opens the
/// socket for a handshake, and answers 426 to any other request. The operation layers ran before, and the handshake
/// passes the steps of an operation: who sent it, its parameters and the handshake method.
pub(crate) fn socket_fns(api: &Api) -> TokenStream {
    let fns = api.messaging.sockets.iter().map(|channel| {
        let name = Name::new(&channel.key);
        let (method, session) = (ident(&snake_with(&name, "socket")), ident(&snake_with(&name, "session")));
        let sending = (!pushes(channel).is_empty())
            .then(|| quote!(.sending(super::operations::#method::Sender(accepted.sender()))));
        let arrived = if channel.security.is_empty() {
            quote!(::honig::__private::Arrived::new(routed, call).anonymous())
        } else {
            quote!(::honig::__private::Arrived::new(routed, call).signed_in(super::operations::#method::security)?)
        };
        quote! {
            async fn #method<A: Api>(
                api: &std::sync::Arc<A>,
                routed: ::honig::__private::Routed<'_>,
                call: OpCall<A>,
            ) -> Result<::honig::Response, Box<RejectedRequest>> {
                if !::honig::websocket::is_upgrade(routed.request) {
                    return Ok(call.refuse(routed.request, ::honig::Rejection::UpgradeRequired));
                }
                let accepted = match ::honig::websocket::accept_socket(routed.request) {
                    Ok(accepted) => accepted,
                    Err(answer) => return Ok(answer),
                };
                let (max_message, keepalive) = (call.max_message(), call.keepalive());
                let req = #arrived.read_body().await?.decode()? #sending;
                let connection = req.call(&**api, A::#method).await?.into_inner();
                let api = std::sync::Arc::clone(api);
                Ok(accepted.open(max_message, keepalive, move |socket| #session(api, connection, socket)))
            }
        }
    });
    quote!(#(#fns)*)
}
