//! `channels.rs`: what the server and the client of the WebSocket channels share. The enums of the text and binary
//! messages of each channel, with the functions that turn them into frames and back for each side that is generated.
//! JSON messages are the unions of `types.rs` and go through Honig's own functions.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::quote;

use crate::asyncapi::read::{Kind, Message, Operation};
use crate::asyncapi::ws::{MESSAGE_UNIONS, Role, Socket};
use crate::emit::rust::names::{pascal_with, snake_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{ident, lit, pascal_ident, snake_ident, type_ident};
use crate::ir::Api;
use crate::ir::names::Name;
use crate::json::Member;

/// The messages each side of `channel` sends, the client's first.
pub(crate) fn sides(channel: &Socket, role: Role) -> (&[Message], &[Message]) {
    match role {
        Role::Server => (&channel.receives, &channel.sends),
        Role::Client => (&channel.sends, &channel.receives),
    }
}

/// Whether the client asks a request and the server answers it: `asks` is the described application's.
pub(crate) fn client_asks(role: Role, asks: bool) -> bool {
    (role == Role::Server) != asks
}

/// Whether every message of `messages` is JSON.
pub(crate) fn json(messages: &[Message]) -> bool {
    messages.iter().all(|m| m.kind == Kind::Json)
}

/// Returns the type of the schema `name` of `types.rs`, as `#types::Name`: `types` is how the file refers to
/// `types.rs`.
pub(crate) fn schema_type(name: &str, types: &TokenStream, space: &Space<'_>) -> Option<TokenStream> {
    let def = space
        .types
        .defs
        .iter()
        .find(|d| d.pointer.as_ref().and_then(|p| p.component_key(Member::Schemas)).as_deref() == Some(name))?;
    let name = type_ident(&def.name);
    Some(quote!(#types::#name))
}

/// Returns the schema keys of the unions of each socket's JSON messages.
pub(crate) fn message_unions(api: &Api) -> BTreeSet<String> {
    api.messaging.sockets.iter().flat_map(|s| MESSAGE_UNIONS.map(|u| format!("{}{u}", s.key))).collect()
}

/// Returns the type of the messages `messages` of `channel` that one side sends, `suffix` naming it: the union of
/// `types.rs` for JSON messages, else the enum of `channels.rs`. `types` and `channels` are how the file refers to them.
pub(crate) fn message_type(
    channel: &Socket,
    messages: &[Message],
    suffix: &str,
    types: &TokenStream,
    channels: &TokenStream,
    space: &Space<'_>,
) -> Option<TokenStream> {
    if messages.is_empty() {
        return None;
    }
    if json(messages) {
        return schema_type(&format!("{}{suffix}", channel.key), types, space);
    }
    let name = ident(&pascal_with(&Name::new(&channel.key), suffix));
    Some(quote!(#channels::#name))
}

/// Returns, for the handshake of each socket, its variant of `Operation` and the static of its `OperationSpec`. A plain
/// `GET` to the address routes to it, and a token source of the client is asked for it.
pub(crate) fn socket_variants(api: &Api) -> Vec<(proc_macro2::Ident, proc_macro2::Ident)> {
    api.messaging
        .sockets
        .iter()
        .map(|channel| {
            let module = snake_with(&Name::new(&channel.key), "socket");
            (ident(&pascal_with(&Name::new(&channel.key), "Socket")), ident(&format!("{}_OP", module.to_uppercase())))
        })
        .collect()
}

/// Returns the `GET` of the handshake of `channel`.
pub(crate) fn handshake<'a>(api: &'a Api, channel: &Socket) -> Option<&'a crate::ir::http::Operation> {
    api.http.handshakes.iter().find(|op| op.pointer == channel.handshake)
}

/// Returns the function that decodes a frame into a message of `messages`, `suffix` naming their side.
pub(crate) fn decode_path(channel: &Socket, messages: &[Message], suffix: &str) -> TokenStream {
    if json(messages) {
        return quote!(::honig::websocket::decode_json);
    }
    let name = ident(&snake_with(&Name::new(&channel.key), &format!("decode {suffix}")));
    quote!(super::channels::#name)
}

/// Returns the function that encodes a message of `messages` as a frame, `suffix` naming their side.
pub(crate) fn encode_path(channel: &Socket, messages: &[Message], suffix: &str, channels: &TokenStream) -> TokenStream {
    if json(messages) {
        return quote!(::honig::websocket::encode_json);
    }
    let name = ident(&snake_with(&Name::new(&channel.key), &format!("encode {suffix}")));
    quote!(#channels::#name)
}

/// Whether a channel of `api` has text or binary messages: only they have items in `channels.rs`.
pub(crate) fn has_items(api: &Api) -> bool {
    api.messaging.sockets.iter().any(|channel| {
        let (from_client, from_server) = sides(channel, channel.role);
        raw(from_client) || raw(from_server)
    })
}

/// Whether one side sends text or binary messages: they get an enum in `channels.rs`.
fn raw(messages: &[Message]) -> bool {
    !messages.is_empty() && !json(messages)
}

/// Returns `channels.rs` for a `server` and a `client`: a side that is not generated gets no function, since only it
/// would call one. The server decodes what the client sends and encodes what it sends back; the client the other way.
pub(crate) fn emit(api: &Api, server: bool, client: bool) -> TokenStream {
    let items = api.messaging.sockets.iter().flat_map(|channel| {
        let name = Name::new(&channel.key);
        let (from_client, from_server) = sides(channel, channel.role);
        [(from_client, "ClientMessage", server, client), (from_server, "ServerMessage", client, server)]
            .into_iter()
            .filter(|(m, ..)| raw(m))
            .map(move |(m, suffix, decodes, encodes)| {
                let ty = ident(&pascal_with(&name, suffix));
                let decode = ident(&snake_with(&name, &format!("decode {suffix}")));
                let encode = ident(&snake_with(&name, &format!("encode {suffix}")));
                let decode = decodes.then(|| decode_fn(&decode, &ty, m));
                let encode = encodes.then(|| encode_fn(&encode, &ty, m));
                let enum_ = raw_enum(&ty, m);
                quote!(#enum_ #decode #encode)
            })
    });
    quote!(#(#items)*)
}

/// Returns the enum of text and binary messages, told apart by the kind of their frame.
fn raw_enum(name: &proc_macro2::Ident, messages: &[Message]) -> TokenStream {
    let variants = messages.iter().map(|m| {
        let variant = pascal_ident(&Name::new(&m.schema));
        match m.kind {
            Kind::Text => quote!(#variant(String)),
            Kind::Binary | Kind::Json => quote!(#variant(::honig::Bytes)),
        }
    });
    quote! {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum #name {
            #(#variants,)*
        }
    }
}

/// Returns the function that decodes a frame as `ty`.
fn decode_fn(name: &proc_macro2::Ident, ty: &proc_macro2::Ident, messages: &[Message]) -> TokenStream {
    let arm = |kind: Kind, frame: TokenStream| {
        let refused = lit(if kind == Kind::Text { "no message is text" } else { "no message is binary" });
        match messages.iter().find(|m| m.kind == kind) {
            Some(m) => {
                let variant = pascal_ident(&Name::new(&m.schema));
                quote!(::honig::websocket::Message::#frame(value) => Ok(#ty::#variant(value)),)
            }
            None => quote! {
                ::honig::websocket::Message::#frame(_) => Err(::honig::websocket::CloseFrame::new(
                    ::honig::websocket::CloseCode::UNSUPPORTED_DATA,
                    #refused,
                )),
            },
        }
    };
    let (text, binary) = (arm(Kind::Text, quote!(Text)), arm(Kind::Binary, quote!(Binary)));
    quote! {
        /// Returns the message a frame carries.
        ///
        /// # Errors
        /// `1003`: no message of this side is carried by its kind of frame.
        pub fn #name(message: ::honig::websocket::Message) -> Result<#ty, ::honig::websocket::CloseFrame> {
            match message { #text #binary }
        }
    }
}

/// Returns the function that encodes a message as a frame.
fn encode_fn(name: &proc_macro2::Ident, ty: &proc_macro2::Ident, messages: &[Message]) -> TokenStream {
    let arms = messages.iter().map(|m| {
        let variant = pascal_ident(&Name::new(&m.schema));
        let frame = if m.kind == Kind::Text { quote!(Text) } else { quote!(Binary) };
        quote!(#ty::#variant(value) => ::honig::websocket::Message::#frame(value),)
    });
    quote! {
        /// Returns the frame that carries a message.
        ///
        /// # Errors
        /// Never: the result has the shape of the JSON functions.
        pub fn #name(message: #ty) -> Result<::honig::websocket::Message, ::honig::websocket::CloseFrame> {
            Ok(match message { #(#arms)* })
        }
    }
}

/// Returns the operation that covers `message`: the first that lists it among those of the client with `from_client`,
/// else among those of the server.
pub(crate) fn operation<'a>(channel: &'a Socket, message: &Message, from_client: bool) -> Option<&'a Operation> {
    let receives = (channel.role == Role::Server) == from_client;
    channel.operations.iter().find(|op| op.receives == receives && op.messages.contains(&message.schema))
}

/// Returns the method of `message` on either side, the client's with `from_client`: named after its operation, and
/// after the message too when the operation lists several.
pub(crate) fn method(channel: &Socket, message: &Message, from_client: bool) -> proc_macro2::Ident {
    snake_ident(&Name::new(&method_wire(channel, message, from_client)))
}

/// Returns what the method of `message` is named after, as [`method`] names it.
pub(crate) fn method_wire(channel: &Socket, message: &Message, from_client: bool) -> String {
    match operation(channel, message, from_client) {
        Some(op) if op.messages.len() == 1 => op.key.clone(),
        Some(op) => format!("{} {}", op.key, message.schema),
        None => message.schema.clone(),
    }
}

/// Returns `message`, the argument of a method of `msg`, as a value of `ty`: the type of `messages`, the side's. One
/// JSON message encodes as itself.
pub(crate) fn wrap(ty: &TokenStream, messages: &[Message], msg: &Message) -> TokenStream {
    if json(messages) && messages.len() == 1 {
        quote!(message)
    } else if json(messages) {
        quote!(#ty::from(message))
    } else {
        let variant = pascal_ident(&Name::new(&msg.schema));
        quote!(#ty::#variant(message))
    }
}

/// Returns the type of the JSON schema `name` under `types`, or `serde_json::Value` when it has none.
pub(crate) fn json_type(name: &str, types: &TokenStream, space: &Space<'_>) -> TokenStream {
    schema_type(name, types, space).unwrap_or_else(|| quote!(::serde_json::Value))
}

/// Returns the type of `message` as its method receives it, in a file that refers to `types.rs` as `types`.
pub(crate) fn argument(message: &Message, types: &TokenStream, space: &Space<'_>) -> TokenStream {
    match message.kind {
        Kind::Json => json_type(&message.schema, types, space),
        Kind::Text => quote!(String),
        Kind::Binary => quote!(::honig::Bytes),
    }
}
