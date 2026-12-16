//! The WebSocket channels of the server: a handshake method on `Api` per channel, the trait of its connections, the
//! sender of what it pushes and the loop that runs one connection.

use proc_macro2::TokenStream;
use quote::quote;

use crate::asyncapi::read::Message;
use crate::asyncapi::ws::{Role, Socket};
use crate::emit::rust::asyncapi::ws::channels::{
    argument, client_asks, decode_path, encode_path, json, json_type, message_type, method, operation, schema_type,
    sides, wrap,
};
use crate::emit::rust::names::{pascal_with, snake_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, ident, lit, pascal_ident, snake_ident, type_ident};
use crate::ir::Api;
use crate::ir::names::Name;
use crate::ir::types::{Kind as TypeKind, Ty};
use crate::json::escape_token;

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

/// Returns the type of the parameters of the address of `channel` and, when it has any, their `Params` with its
/// decoder.
pub(crate) fn handshake_params(channel: &Socket, space: &Space<'_>) -> (TokenStream, Option<TokenStream>) {
    if channel.parameters.is_empty() {
        return (quote!(()), None);
    }
    let (fields, decodes): (Vec<TokenStream>, Vec<TokenStream>) = channel
        .parameters
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let name = snake_ident(&Name::new(&p.name));
            let types = quote!(super::super::types);
            let ty = p.schema.as_deref().and_then(|s| schema_type(s, &types, space)).unwrap_or_else(|| quote!(String));
            let (doc, at) = (doc_opt(p.doc.as_deref()), lit(&format!("/path/{}", p.name)));
            let i = proc_macro2::Literal::usize_unsuffixed(i);
            let field = quote!(#doc pub #name: #ty,);
            let decode =
                quote!(#name: ::honig::__private::path_param(captures, #i, ::honig::__private::Style::Simple, #at)?,);
            (field, decode)
        })
        .unzip();
    let decode = quote! {
        /// The parameters of the address.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Params {
            #(#fields)*
        }

        impl ::honig::__private::DecodeRequest for Params {
            fn decode_request(incoming: ::honig::__private::DecoderInput<'_>) -> Result<Self, ::honig::Rejection> {
                let ::honig::__private::DecoderInput { captures, .. } = incoming;
                Ok(Self { #(#decodes)* })
            }
        }
    };
    (quote!(Params), Some(decode))
}

/// Returns the items of `Api` for the channels: the type of each channel's connections and its handshake method.
pub(crate) fn api_items(api: &Api) -> TokenStream {
    let items = api.messaging.sockets.iter().map(|channel| {
        let name = Name::new(&channel.key);
        let socket = ident(&pascal_with(&name, "Socket"));
        let method = ident(&snake_with(&name, "socket"));
        let doc = format!(" Accepts or refuses a connection to `{}`: `req` is its handshake.", channel.address);
        let req = request_ty(channel, &quote!(super::operations));
        quote! {
            type #socket: #socket;

            #[doc = #doc]
            fn #method(&self, req: #req) -> impl Future<Output = Result<Self::#socket, ApiError>> + Send;
        }
    });
    quote!(#(#items)*)
}

/// Returns the scaffold of the channels: the items of `impl api::Api` for each, and the type of its connections with
/// one `todo!()` per message that it answers.
#[cfg(feature = "scaffold")]
pub(crate) fn scaffold(api: &Api, space: &Space<'_>) -> (Vec<TokenStream>, Vec<TokenStream>) {
    let module = quote!(api);
    api.messaging
        .sockets
        .iter()
        .map(|channel| {
            let name = Name::new(&channel.key);
            let socket = ident(&pascal_with(&name, "Socket"));
            let connection = ident(&pascal_with(&name, "Connection"));
            let accept = ident(&snake_with(&name, "socket"));
            let req = request_ty(channel, &quote!(ops));
            let item = quote! {
                type #socket = #connection;

                async fn #accept(&self, _req: #req) -> Result<#connection, api::ApiError> {
                    Ok(#connection)
                }
            };
            let (from_client, _) = sides(channel, channel.role);
            let methods = from_client.iter().map(|m| {
                let (method, arg) = (method(channel, m, true), argument(m, &quote!(#module::types), space));
                let returns = reply_type(channel, m, &module, space);
                quote! {
                    async fn #method(&mut self, message: #arg) -> Result<#returns, ::honig::websocket::CloseFrame> {
                        todo!()
                    }
                }
            });
            let doc = format!(" The state of one connection to `{}`.", channel.address);
            let connection = quote! {
                #[doc = #doc]
                struct #connection;

                impl api::server::#socket for #connection {
                    #(#methods)*
                }
            };
            (item, connection)
        })
        .unzip()
}

/// Returns the trait, the sender and the connection loop of each channel.
pub(crate) fn channel_items(api: &Api, space: &Space<'_>) -> TokenStream {
    let items = api.messaging.sockets.iter().map(|channel| {
        let role = channel.role;
        let (from_client, from_server) = sides(channel, role);
        let name = Name::new(&channel.key);
        let socket = ident(&pascal_with(&name, "Socket"));
        let server =
            message_type(channel, from_server, "ServerMessage", &quote!(super::types), &quote!(super::channels), space);
        let methods = from_client.iter().map(|m| {
            let method = method(channel, m, true);
            let arg = argument(m, &quote!(super::types), space);
            let returns = reply_type(channel, m, &quote!(super), space);
            let doc = match operation(channel, m, true).and_then(|op| op.doc.as_deref()) {
                Some(doc) => format!(" {doc}"),
                None => format!(" Answers the message `{}`.", m.schema),
            };
            quote! {
                #[doc = #doc]
                ///
                /// An error closes the connection with its code.
                fn #method(&mut self, message: #arg)
                    -> impl Future<Output = Result<#returns, ::honig::websocket::CloseFrame>> + Send;
            }
        });
        let sender = ident(&pascal_with(&name, "Sender"));
        let pushes = pushes(channel);
        let sender_type = match server.as_ref().filter(|_| !pushes.is_empty()) {
            Some(ty) => {
                let encode = encode_path(channel, from_server, "ServerMessage");
                let pushers = pushes.iter().map(|m| {
                    let (name, arg) = (method(channel, m, false), argument(m, &quote!(super::types), space));
                    let value = wrap(ty, from_server, m);
                    let doc = match operation(channel, m, false).and_then(|op| op.doc.as_deref()) {
                        Some(doc) => format!(" {doc}"),
                        None => format!(" Sends the message `{}`.", m.schema),
                    };
                    quote! {
                        #[doc = #doc]
                        ///
                        /// # Errors
                        /// The connection is closed, or the message does not encode.
                        pub async fn #name(&mut self, message: #arg) -> Result<(), ::honig::websocket::SocketError> {
                            let frame = #encode(#value)
                                .map_err(|close| {
                                    ::honig::websocket::SocketError::Transport(close.reason().to_owned())
                                })?;
                            self.0.send(frame).await
                        }
                    }
                });
                let doc = format!(
                    " Sends messages to the client of a connection to `{}`, from the handshake on: a message sent \
                     before the connection opens waits for it.",
                    channel.address
                );
                Some(quote! {
                    #[doc = #doc]
                    #[derive(Debug, Clone)]
                    pub struct #sender(::honig::websocket::Sender);

                    impl #sender {
                        #(#pushers)*

                        /// Closes the connection with `frame`, such as when the server goes away. Every send after
                        /// it fails.
                        ///
                        /// # Errors
                        /// The connection is gone.
                        pub async fn close(&mut self, frame: ::honig::websocket::CloseFrame)
                            -> Result<(), ::honig::websocket::SocketError> {
                            self.0.close(frame).await
                        }
                    }
                })
            }
            None => None,
        };
        let session = session_fn(channel, role, &socket, space);
        let doc = format!(" A connection to `{}`.", channel.address);
        quote! {
            #[doc = #doc]
            pub trait #socket: Send + 'static {
                #(#methods)*
            }

            #sender_type
            #session
        }
    });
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
    let at = format!("/components/schemas/{}", escape_token(&format!("{}ClientMessage", channel.key)));
    let def = defs.iter().find(|d| d.pointer.as_deref() == Some(at.as_str()))?;
    let (scrutinee, union_def) = if let TypeKind::Checked(checked) = &def.kind {
        let Ty::Named(id) = &checked.base else { return None };
        (quote!(message.into_inner()), defs.get(id.0)?)
    } else {
        (quote!(message), def)
    };
    let TypeKind::Union(union) = &union_def.kind else { return None };
    let ty = type_ident(&union_def.name);
    let arms = union.variants.iter().filter_map(|v| {
        let Ty::Named(id) = &v.ty else { return None };
        let schema = defs.get(id.0)?.pointer.as_deref()?.strip_prefix("/components/schemas/")?;
        let schema = schema.replace("~1", "/").replace("~0", "~");
        let variant = pascal_ident(&v.name);
        Some((schema, quote!(super::types::#ty::#variant(message))))
    });
    Some((scrutinee, arms.collect()))
}

/// Returns the loop that runs one connection of `channel` with the `Api`'s connection.
fn session_fn(channel: &Socket, role: Role, socket: &proc_macro2::Ident, space: &Space<'_>) -> TokenStream {
    let session = ident(&snake_with(&Name::new(&channel.key), "session"));
    let (from_client, from_server) = sides(channel, role);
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
        let encode = encode_path(channel, from_server, "ServerMessage");
        (quote!(message), quote!(#decode(message)), encode)
    };
    let call = |m: &Message| {
        let method = method(channel, m, true);
        if answers(channel, m).is_empty() {
            quote!(connection.#method(message).await.map(|()| None))
        } else {
            quote!(connection.#method(message).await.and_then(#encode).map(Some))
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
    let connection = if from_client.is_empty() { quote!(_connection) } else { quote!(mut connection) };
    let body = if from_client.is_empty() {
        quote!(while socket.recv().await.is_some() {})
    } else {
        receive_loop(&decoded, &decode, &dispatch)
    };
    quote! {
        async fn #session<S: #socket>(#connection: S, mut socket: ::honig::websocket::Socket) {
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
                let answered: Result<Option<::honig::websocket::Message>, ::honig::websocket::CloseFrame> = #dispatch;
                match answered {
                    Ok(Some(frame)) => {
                        if socket.send(frame).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(close) => {
                        socket.close(close).await;
                        return;
                    }
                }
            }
    }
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
        let sending = (!pushes(channel).is_empty()).then(|| {
            let sender = ident(&pascal_with(&name, "Sender"));
            quote!(.sending(#sender(accepted.sender())))
        });
        let arrived = if channel.security.is_empty() {
            quote!(::honig::__private::Arrived::new(routed, call).anonymous())
        } else {
            quote!(::honig::__private::Arrived::new(routed, call).signed_in(super::operations::#method::security)?)
        };
        quote! {
            async fn #method<A: Api>(
                api: &A,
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
                let max_message = call.max_message();
                let req = #arrived.read_body().await?.decode()? #sending;
                let connection = req.call(api, A::#method).await?.into_inner();
                Ok(accepted.open(max_message, move |socket| #session(connection, socket)))
            }
        }
    });
    quote!(#(#fns)*)
}
