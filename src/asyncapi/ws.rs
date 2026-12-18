//! The WebSocket side of AsyncAPI channels (WebSockets Bindings 0.1.0): one [`Socket`] per address.
//!
//! A WebSocket connection goes to one address, so the channels at one address share it: their messages of each
//! direction form one union: `{socket}ClientMessage`, and `{socket}ServerMessage` of those that the server sends on its
//! own, without the messages that only reply.

use serde_json::{Map, Value, json};

use crate::asyncapi::read::{Channel, Kind, Message, Operation, Reply, Security, Server};
use crate::diag::Diagnostics;
use crate::json::{Fields, Keyword, Member, Pointer, join, referred_component};

/// The side of a WebSocket connection an application is. `send` and `receive` are the application's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Role {
    /// It accepts connections.
    #[default]
    Server,
    /// It opens them.
    Client,
}

/// A WebSocket connection: the channels at one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Socket {
    /// Its name: the key of the one WebSocket server of its channels when they are all of that server's WebSocket
    /// channels and more than one, else the key of its first channel.
    pub key: String,
    /// Where its first channel is in the document.
    pub pointer: Pointer,
    /// The path the handshake goes to, after the base URL: the address, with `{parameter}` templates.
    pub address: String,
    /// Where the `GET` of its handshake is in the `OpenAPI` document: the parameters of its address, query and
    /// headers.
    pub handshake: Pointer,
    /// The side the application is.
    pub role: Role,
    /// The messages the application sends.
    pub sends: Vec<Message>,
    /// The messages the application receives.
    pub receives: Vec<Message>,
    /// Each request with the messages that answer it.
    pub replies: Vec<Reply>,
    /// The operations of its channels.
    pub operations: Vec<Operation>,
    /// What its handshake asks for: any one alternative lets a client in, as an operation's `security`. Empty when
    /// it asks for nothing.
    pub security: Vec<Vec<crate::requirement::Requirement>>,
}

/// Marks a path item of `components/pathItems` as the handshake of a WebSocket. Its value is the address.
pub(crate) const HANDSHAKE: &str = "x-honig-handshake";

/// Returns the sockets of the channels of `openapi`, their message unions added to its schemas and the `GET` of their
/// handshakes to its path items.
pub(crate) fn read(channels: &[Channel], role: Role, openapi: &mut Value, diags: &mut Diagnostics) -> Vec<Socket> {
    let Some(schemas) = openapi.pointer_mut("/components/schemas").and_then(Value::as_object_mut) else {
        return vec![];
    };
    let mut sockets: Vec<Socket> = vec![];
    // The channels of each socket and the parameters of its handshake.
    let mut members: Vec<Vec<&Channel>> = vec![];
    let mut handshakes: Vec<Vec<Value>> = vec![];
    for channel in channels {
        let Some((address, mut parameters)) = handshake(channel, schemas, diags) else { continue };
        let at = match sockets.iter().position(|s| s.address == address) {
            Some(at) => at,
            None => {
                members.push(vec![]);
                parameters.splice(0..0, path_parameters(channel, &address, schemas, diags));
                handshakes.push(parameters);
                sockets.push(Socket {
                    key: channel.key.clone(),
                    pointer: channel.pointer.clone(),
                    address,
                    handshake: Pointer::root(),
                    role,
                    sends: vec![],
                    receives: vec![],
                    replies: vec![],
                    operations: vec![],
                    security: vec![],
                });
                sockets.len() - 1
            }
        };
        members[at].push(channel);
        let socket = &mut sockets[at];
        for (from, to) in [(&channel.sends, &mut socket.sends), (&channel.receives, &mut socket.receives)] {
            for message in from {
                if !to.contains(message) {
                    to.push(message.clone());
                }
            }
        }
        for reply in &channel.replies {
            if !socket.replies.contains(reply) {
                socket.replies.push(reply.clone());
            }
        }
        socket.operations.extend(channel.operations.iter().cloned());
    }
    let named: Vec<Option<String>> = members.iter().map(|m| server_key(m, channels)).collect();
    for ((socket, channels), named) in sockets.iter_mut().zip(&members).zip(named) {
        if let Some(key) = named {
            socket.key = key;
        }
        socket.security = security(channels, diags);
        for m in socket.sends.iter().chain(&socket.receives) {
            if let Some((at, _)) = &m.headers {
                diags.warning(at.clone(), "a WebSocket message has no headers: these are left out");
            }
        }
        frames(&mut socket.sends, diags);
        frames(&mut socket.receives, diags);
        let known = |s: &String| socket.sends.iter().chain(&socket.receives).any(|m| &m.schema == s);
        socket.replies.retain(|r| known(&r.request));
        for r in &mut socket.replies {
            r.answers.retain(known);
        }
        socket.replies.retain(|r| !r.answers.is_empty());
        for op in &mut socket.operations {
            op.messages.retain(known);
        }
        unions(socket, schemas);
    }
    let mut items = Map::new();
    for (socket, parameters) in sockets.iter_mut().zip(handshakes) {
        let item = json!({ HANDSHAKE: socket.address, "get": { Member::Parameters.as_str(): parameters } });
        socket.handshake = join(&join(&Pointer::from_escaped("/components/pathItems"), &socket.key), "get");
        items.insert(socket.key.clone(), item);
    }
    if !items.is_empty() {
        openapi[Member::Components.as_str()][Member::PathItems.as_str()] = Value::Object(items);
    }
    sockets
}

/// Returns the key of the WebSocket server that the channels `members` of one socket run on, when they are several, run
/// on that one WebSocket server only, and are all of its WebSocket channels: one address carries the whole server.
fn server_key(members: &[&Channel], channels: &[Channel]) -> Option<String> {
    let [first, _, ..] = members else { return None };
    let ws = |c: &Channel| c.servers.iter().filter(|s| s.is_websocket()).map(|s| s.key.clone()).collect::<Vec<_>>();
    let [key] = ws(first).try_into().ok()?;
    let alone = members.iter().all(|c| ws(c) == [key.clone()]);
    let whole =
        channels.iter().filter(|c| ws(c).contains(&key)).all(|c| members.iter().any(|m| m.pointer == c.pointer));
    (alone && whole).then_some(key)
}

/// Returns the side the application is, as its operations with `reply` show: one that only answers is the server, one
/// that only asks is the client. When none or both show, nothing shows it: the server's, with a warning.
pub(crate) fn role(channels: &[Channel], diags: &mut Diagnostics) -> Role {
    let websocket: Vec<&Channel> = channels.iter().filter(|c| on_websocket(c)).collect();
    let generated = channels.iter().filter(|c| c.servers.iter().any(Server::is_generated));
    let replies = || generated.clone().flat_map(|c| &c.replies);
    let shown = match (replies().any(|r| !r.asks), replies().any(|r| r.asks)) {
        (true, false) => return Role::Server,
        (false, true) => return Role::Client,
        (true, true) => "some operations answer with a `reply` and others ask for one",
        (false, false) => "no operation has a `reply`",
    };
    if websocket.iter().any(|c| !c.sends.is_empty() || !c.receives.is_empty()) {
        diags.warning(
            Pointer::from_escaped("/operations"),
            format!(
                "{shown}, so nothing shows whether this document describes the server or the client: Honig reads it \
                 as the server's, `receive` for what clients send"
            ),
        );
    }
    Role::Server
}

/// Returns whether `channel` runs on a WebSocket server.
pub(crate) fn on_websocket(channel: &Channel) -> bool {
    channel.servers.iter().any(Server::is_websocket)
}

/// Returns the path of the handshake of `channel` and the parameters of its query and headers, one per property of
/// their schemas. `None` when it opens no WebSocket connection Honig generates, with a warning when it runs on a
/// WebSocket server.
fn handshake(channel: &Channel, schemas: &Map<String, Value>, diags: &mut Diagnostics) -> Option<(String, Vec<Value>)> {
    channel.servers.iter().any(Server::is_websocket).then_some(())?;
    let (key, at) = (&channel.key, &channel.pointer);
    let Some(address) = &channel.address else {
        diags.warning(
            join(at, Member::Address.as_str()),
            format!("channel `{key}` has no address: Honig generates nothing for it"),
        );
        return None;
    };
    let ws = channel.bindings.keyword(Member::Ws).unwrap_or(&Value::Null);
    if let Some(method) = ws.keyword(Member::Method).and_then(Value::as_str).filter(|m| !m.eq_ignore_ascii_case("GET"))
    {
        diags.warning(
            join(&join(&join(at, Member::Bindings.as_str()), Member::Ws.as_str()), Member::Method.as_str()),
            format!(
                "a WebSocket handshake is a GET (RFC 6455 section 4.1), not a {method}: Honig generates nothing for \
                 channel `{key}`"
            ),
        );
        return None;
    }
    let mut parameters = vec![];
    for (field, location) in [(Member::Query.as_str(), "query"), (Member::Headers.as_str(), "header")] {
        let Some(schema) = ws.get(field) else { continue };
        let at = join(&join(&join(at, Member::Bindings.as_str()), Member::Ws.as_str()), field);
        let upgraded = crate::asyncapi::read::schema_2020(schema, &at, diags);
        parameters.extend(properties(&upgraded, location, schemas, &at, diags));
    }
    Some((address.clone(), parameters))
}

/// Returns a parameter in `location` per property of the object schema `schema` at `at`, required as it lists them. A
/// boolean `additionalProperties` is allowed: a request carries only the parameters it lists. A schema with any other
/// keyword fails: a parameter carries one property.
pub(super) fn properties(
    schema: &Value,
    location: &str,
    schemas: &Map<String, Value>,
    at: &Pointer,
    diags: &mut Diagnostics,
) -> Vec<Value> {
    let referred = schema
        .keyword(Keyword::Ref)
        .and_then(Value::as_str)
        .and_then(|r| referred_component(r, Member::Schemas))
        .and_then(|name| schemas.get(&name));
    let schema = referred.unwrap_or(schema);
    let known =
        [Keyword::Type, Keyword::Properties, Keyword::Required, Keyword::Title, Keyword::Description, Keyword::Comment];
    let other = schema
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| !(Keyword::of(k) == Some(Keyword::AdditionalProperties) && v.is_boolean()))
        .map(|(k, _)| k.as_str())
        .find(|k| !Keyword::of(k).is_some_and(|k| known.contains(&k)));
    let properties = schema.keyword(Keyword::Properties).and_then(Value::as_object);
    let object = schema.keyword(Keyword::Type).is_none_or(|t| t == "object");
    let (Some(properties), true, None) = (properties, object, other) else {
        diags.error(
            at,
            "Honig reads each `properties` member of an object schema as one parameter or header: write the \
             schema as `type: object` with `properties`, `required` and a boolean `additionalProperties` only",
        );
        return vec![];
    };
    let required: Vec<&str> = schema
        .keyword(Keyword::Required)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    properties
        .iter()
        .map(|(name, property)| {
            let mut parameter = json!({ Member::Name.as_str(): name, Member::In.as_str(): location, Member::Schema.as_str(): property });
            if required.contains(&name.as_str()) {
                parameter[Member::Required.as_str()] = Value::Bool(true);
            }
            if let Some(doc) = property.keyword(Keyword::Description) {
                parameter[Member::Description.as_str()] = doc.clone();
            }
            parameter
        })
        .collect()
}

/// Returns the path parameter of each `{parameter}` of `address`, the address of `channel`, with the `default` that a
/// client may leave it at. An `enum` is added to `schemas` as a string schema named after the channel and the
/// parameter. A `default` outside the `enum` fails at its pointer.
pub(super) fn path_parameters(
    channel: &Channel,
    address: &str,
    schemas: &mut Map<String, Value>,
    diags: &mut Diagnostics,
) -> Vec<Value> {
    let names = address.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|(name, _)| name);
    names
        .map(|name| {
            let declared = channel.parameters.get(name);
            let default = declared.and_then(|p| p.keyword(Member::Default));
            let mut schema = match declared.and_then(|p| p.keyword(Keyword::Enum)) {
                Some(values) => {
                    if let Some(default) = default.filter(|d| values.as_array().is_some_and(|v| !v.contains(d))) {
                        let parameter = join(&join(&channel.pointer, Member::Parameters.as_str()), name);
                        diags.error(
                            join(&parameter, Member::Default.as_str()),
                            format!("the default `{default}` is none of the `enum` of parameter `{name}`"),
                        );
                    }
                    let mut chars = name.chars();
                    let first = chars.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
                    let schema = format!("{}{first}{}", channel.key, chars.as_str());
                    schemas.insert(schema.clone(), json!({Keyword::Type.as_str(): "string", Keyword::Enum.as_str(): values}));
                    json!({ Keyword::Ref.as_str(): format!("#{}", Pointer::component(Member::Schemas, &schema)) })
                }
                None => json!({Keyword::Type.as_str(): "string"}),
            };
            if let Some(default) = default {
                schema[Keyword::Default.as_str()] = default.clone();
            }
            // A value keeps the characters that a path segment allows (RFC 3986 `pchar`): `btcusdt@aggTrade` goes out as
            // written, `/`, `?` and `#` are percent-encoded.
            let mut parameter =
                json!({ Member::Name.as_str(): name, Member::In.as_str(): "path", Member::Required.as_str(): true, Member::AllowReserved.as_str(): true, Member::Schema.as_str(): schema });
            if let Some(doc) = declared.and_then(|p| p.keyword(Member::Description)) {
                parameter[Member::Description.as_str()] = doc.clone();
            }
            parameter
        })
        .collect()
}

/// Returns what the handshake of the socket of `channels` asks for: the `security` of their WebSocket server and the
/// one that every operation lists, each alternative of the one with each of the other. Operations that list different
/// `security`, or not all of them any, warn, and the handshake method checks theirs. A list of schemes that none can check warns,
/// and the handshake method checks it.
fn security(channels: &[&Channel], diags: &mut Diagnostics) -> Vec<Vec<crate::requirement::Requirement>> {
    let mut servers: Vec<&Security> = vec![];
    for server in channels.iter().flat_map(|c| &c.servers).filter(|s| s.is_websocket()) {
        if let Some(security) = &server.security
            && !servers.iter().any(|s| s.pointer == security.pointer)
        {
            servers.push(security);
        }
    }
    if let [first, rest @ ..] = servers.as_slice() {
        for other in rest.iter().filter(|o| o.schemes != first.schemes) {
            let message = format!(
                "the handshake checks the `security` at {} of the first server: this one differs",
                first.pointer
            );
            diags.warning(other.pointer.clone(), message);
        }
    }
    let all: Vec<&Option<Security>> = channels.iter().flat_map(|c| &c.operations).map(|o| &o.security).collect();
    let operations: Vec<&Security> = all.iter().filter_map(|s| s.as_ref()).collect();
    let every = operations.len() == all.len();
    let operation = match operations.as_slice() {
        [] => None,
        [first, rest @ ..] if every && rest.iter().all(|o| o.schemes == first.schemes) => Some(*first),
        ops => {
            for op in ops {
                diags.warning(
                    op.pointer.clone(),
                    "the operations of one connection list different `security`, and its handshake checks one: list \
                     it on the server, or the same on every operation. Check it in the handshake method",
                );
            }
            None
        }
    };
    let sides: Vec<&Security> = servers.first().copied().into_iter().chain(operation).collect();
    for side in sides.iter().filter(|s| s.schemes.is_empty()) {
        diags.warning(
            side.pointer.clone(),
            "the generated handshake checks none of these schemes: check them in the handshake method",
        );
    }
    joined(&sides)
}

/// Returns the alternatives of the `security` lists `sides` together: each alternative of one with each of every
/// other. A list without a scheme adds nothing.
pub(super) fn joined(sides: &[&Security]) -> Vec<Vec<crate::requirement::Requirement>> {
    sides
        .iter()
        .filter(|s| !s.schemes.is_empty())
        .fold(vec![vec![]], |alternatives, side| {
            let joined = alternatives.iter().flat_map(|alternative| side.schemes.iter().map(|s| with(alternative, s)));
            joined.collect()
        })
        .into_iter()
        .filter(|alternative: &Vec<_>| !alternative.is_empty())
        .collect()
}

/// Returns `alternative` that also asks for `scheme` with its scopes: a scheme it asks for already gets the scopes
/// it lacks.
fn with(
    alternative: &[crate::requirement::Requirement],
    (scheme, scopes): &(String, Vec<String>),
) -> Vec<crate::requirement::Requirement> {
    let mut joined = alternative.to_vec();
    match joined.iter_mut().find(|r| &r.scheme == scheme) {
        Some(found) => {
            let lacking: Vec<String> = scopes.iter().filter(|s| !found.scopes.contains(s)).cloned().collect();
            found.scopes.extend(lacking);
        }
        None => joined.push(crate::requirement::Requirement { scheme: scheme.clone(), scopes: scopes.clone() }),
    }
    joined
}

/// Leaves out of `messages` those their frames cannot tell apart, with a warning at each: JSON and other text share
/// text frames, and two messages of one other kind share their frames.
fn frames(messages: &mut Vec<Message>, diags: &mut Diagnostics) {
    let json = messages.iter().any(|m| m.kind == Kind::Json);
    let (mut text, mut binary) = (false, false);
    messages.retain(|m| {
        let seen = match m.kind {
            Kind::Json => return true,
            Kind::Text => std::mem::replace(&mut text, true),
            Kind::Binary => std::mem::replace(&mut binary, true),
        };
        let reason = if json {
            "the JSON messages of this connection go in its frames too"
        } else if seen {
            "an earlier message of this connection goes in the same kind of frame"
        } else {
            return true;
        };
        diags.warning(
            m.pointer.clone(),
            format!("{reason}, so a frame cannot tell them apart: this message is left out"),
        );
        false
    });
}

/// Adds the union of each direction of `socket` and the union of the answers of each request with several.
/// The suffixes of the unions of a socket's messages: those its client sends, then those its server sends.
pub(crate) const MESSAGE_UNIONS: [&str; 2] = ["ClientMessage", "ServerMessage"];

fn unions(socket: &Socket, schemas: &mut Map<String, Value>) {
    let refs = |names: &mut dyn Iterator<Item = &String>| -> Value {
        let refs: Vec<Value> = names
            .map(|s| json!({ Keyword::Ref.as_str(): format!("#{}", Pointer::component(Member::Schemas, s)) }))
            .collect();
        json!({ Keyword::OneOf.as_str(): refs })
    };
    let sides = match socket.role {
        Role::Server => [&socket.receives, &socket.sends],
        Role::Client => [&socket.sends, &socket.receives],
    };
    // An operation sends what the server sends on its own; a message that only replies is no operation's.
    let pushed = |m: &&Message| {
        socket
            .operations
            .iter()
            .any(|op| op.receives == (socket.role == Role::Client) && op.messages.contains(&m.schema))
    };
    for ((messages, side), server) in sides.into_iter().zip(MESSAGE_UNIONS).zip([false, true]) {
        // Text and binary messages are told apart by the kind of their frame: their enum is not a schema.
        if messages.iter().any(|m| m.kind != Kind::Json) {
            continue;
        }
        let members: Vec<&Message> = messages.iter().filter(|m| !server || pushed(m)).collect();
        if !members.is_empty() {
            schemas.insert(format!("{}{side}", socket.key), refs(&mut members.iter().map(|m| &m.schema)));
        }
    }
    let json = |s: &String| socket.sends.iter().chain(&socket.receives).any(|m| &m.schema == s && m.kind == Kind::Json);
    // A request with several answers waits for any of them: their union is the reply.
    for reply in socket.replies.iter().filter(|r| r.answers.len() > 1 && r.answers.iter().all(json)) {
        schemas.insert(format!("{}Reply", reply.request), refs(&mut reply.answers.iter()));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Role;
    use crate::diag::{Diagnostics, Level};

    fn read(text: &str) -> (serde_json::Value, crate::asyncapi::Messaging, Diagnostics) {
        let mut diags = Diagnostics::default();
        let (openapi, messaging) =
            crate::asyncapi::read(&crate::parse::parse_str(text).unwrap().0, &mut diags).unwrap();
        (openapi, messaging, diags)
    }

    const ORDERS: &str = r"
asyncapi: 3.1.0
info: {title: Orders, version: 1.0.0}
servers:
  live: {host: shop.example.com, protocol: wss, pathname: /live}
channels:
  orders:
    address: /v1/orders
    messages:
      subscribe: {$ref: '#/components/messages/Subscribe'}
      subscribed: {payload: {type: object}}
    bindings: {ws: {query: {type: object, properties: {locale: {type: string}}}}}
  quotes:
    address: /v1/orders
    messages: {quote: {payload: {type: object}}}
operations:
  receiveSubscribe:
    action: receive
    channel: {$ref: '#/channels/orders'}
    messages: [{$ref: '#/channels/orders/messages/subscribe'}]
    reply: {messages: [{$ref: '#/channels/orders/messages/subscribed'}]}
  sendQuote: {action: send, channel: {$ref: '#/channels/quotes'}}
components:
  messages:
    Subscribe: {payload: {type: object}}
";

    /// The channels at one address share one connection: one socket at the address, one union per direction, the
    /// server's without the messages that only reply. The server's `pathname` is part of the base URL, as the path of
    /// an OpenAPI server is. The socket carries every channel of its server, so it is named after the server.
    #[test]
    fn channels_at_one_address_share_a_socket() {
        let (openapi, messaging, _) = read(ORDERS);
        let [socket] = messaging.sockets.as_slice() else { panic!("{:?}", messaging.sockets) };
        assert_eq!((socket.key.as_str(), socket.address.as_str()), ("live", "/v1/orders"));
        assert_eq!(socket.role, Role::Server);
        let locale = openapi.pointer("/components/pathItems/live/get/parameters/0").unwrap();
        assert_eq!(locale, &json!({"name": "locale", "in": "query", "schema": {"type": "string"}}));
        let schemas = openapi.pointer("/components/schemas").unwrap();
        let sent: Vec<&str> = schemas["liveServerMessage"]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["$ref"].as_str().unwrap())
            .collect();
        assert_eq!(sent, ["#/components/schemas/quote"]);
    }

    /// A socket that shares its server with a channel at another address keeps the key of its first channel.
    #[test]
    fn a_socket_beside_another_keeps_its_channel_key() {
        let text = ORDERS
            .replace("components:", "  sendStock: {action: send, channel: {$ref: '#/channels/stock'}}\ncomponents:")
            .replace(
                "operations:",
                "  stock: {address: /v1/stock, messages: {level: {payload: {type: object}}}}\noperations:",
            );
        let (_, messaging, _) = read(&text);
        let keys: Vec<&str> = messaging.sockets.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["orders", "stock"]);
    }

    /// RFC 6455 section 4.1: the handshake is a GET. Another method warns and its channel generates nothing.
    #[test]
    fn a_post_handshake_warns() {
        let (_, messaging, diags) =
            read(&ORDERS.replace("bindings: {ws: {query:", "bindings: {ws: {method: POST, query:"));
        let method = diags.iter().find(|d| d.pointer.as_str() == "/channels/orders/bindings/ws/method").unwrap();
        assert_eq!(method.level, Level::Warning);
        assert_eq!(messaging.sockets[0].key, "quotes");
    }

    /// Text frames cannot tell JSON from other text: the text message warns and is left out.
    #[test]
    fn text_beside_json_is_left_out() {
        let (_, messaging, diags) =
            read(&ORDERS.replace("quote: {payload:", "quote: {contentType: text/plain, payload:"));
        assert!(messaging.sockets[0].sends.iter().all(|m| m.schema != "quote"));
        assert!(
            diags.iter().any(|d| d.pointer.as_str() == "/channels/quotes/messages/quote" && d.level == Level::Warning)
        );
    }

    /// An operation that answers with a `reply` beside one that asks for one shows neither side: the document is read
    /// as the server's, with a warning.
    #[test]
    fn replies_both_ways_warn() {
        let asks = "  sendQuote:\n    action: send\n    channel: {$ref: '#/channels/quotes'}\n    reply: {messages: [{$ref: '#/channels/quotes/messages/quote'}]}\n";
        let (_, messaging, diags) =
            read(&ORDERS.replace("  sendQuote: {action: send, channel: {$ref: '#/channels/quotes'}}\n", asks));
        assert_eq!(messaging.sockets[0].role, Role::Server);
        let warned: Vec<(&str, Level)> = diags.iter().map(|d| (d.pointer.as_str(), d.level)).collect();
        assert_eq!(warned, [("/operations", Level::Warning)]);
    }

    /// Message headers cannot be carried: they warn.
    #[test]
    fn headers_warn() {
        let text = ORDERS.replace("Subscribe: {payload:", "Subscribe: {headers: {type: object}, payload:");
        let (_, _, diags) = read(&text);
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/components/messages/Subscribe/headers"]);
    }

    /// Returns `ORDERS` with the `security` `security` on its server and the schemes `schemes`.
    fn secured(security: &str, schemes: &str) -> String {
        ORDERS
            .replace("protocol: wss,", &format!("protocol: wss, security: {security},"))
            .replace("components:\n", &format!("components:\n  securitySchemes: {schemes}\n"))
    }

    /// The handshake asks for the `security` of its server, each scheme one alternative with the scopes that it lists.
    /// The OpenAPI document gets each scheme as the scheme of the same HTTP credential.
    #[test]
    fn a_handshake_asks_for_the_security_of_its_server() {
        let text = secured(
            "[{$ref: '#/components/securitySchemes/key'}, {$ref: '#/components/securitySchemes/staff'}]",
            "{key: {type: httpApiKey, name: key, in: query}, staff: {type: oauth2, scopes: [catalog:read], \
             flows: {clientCredentials: {tokenUrl: 'https://shop.example.com/token', \
             availableScopes: {'catalog:read': Reads the catalog}}}}}",
        );
        let (openapi, messaging, diags) = read(&text);
        assert!(diags.is_empty(), "{diags:?}");
        let [socket] = messaging.sockets.as_slice() else { panic!("{:?}", messaging.sockets) };
        let alternatives: Vec<Vec<(&str, Vec<&str>)>> = socket
            .security
            .iter()
            .map(|alt| alt.iter().map(|r| (r.scheme.as_str(), r.scopes.iter().map(String::as_str).collect())).collect())
            .collect();
        assert_eq!(alternatives, [vec![("key", vec![])], vec![("staff", vec!["catalog:read"])]]);
        let schemes = openapi.pointer("/components/securitySchemes").unwrap();
        assert_eq!(schemes["key"], json!({"type": "apiKey", "name": "key", "in": "query"}));
        let flow = &schemes["staff"]["flows"]["clientCredentials"];
        assert_eq!(flow["scopes"], json!({"catalog:read": "Reads the catalog"}));
    }

    /// A 2.x requirement with scopes upgrades to a copy of its scheme with them: the handshake asks for that scheme
    /// and those scopes.
    #[test]
    fn a_handshake_asks_for_the_scopes_of_a_2x_requirement() {
        let (_, messaging, _) = read(
            r"
asyncapi: 2.6.0
info: {title: Stock, version: 1.0.0}
servers:
  shop: {url: wss://shop.example.com, protocol: wss, security: [{staff: [stock:read]}]}
channels:
  /stock: {subscribe: {message: {payload: {type: object}}}}
components:
  securitySchemes:
    staff: {type: oauth2, flows: {clientCredentials: {tokenUrl: /token, scopes: {stock:read: Reads stock}}}}
",
        );
        let [socket] = messaging.sockets.as_slice() else { panic!("{:?}", messaging.sockets) };
        assert_eq!(alternatives(&socket.security), [vec![("staff", vec!["stock:read"])]]);
    }

    /// The schemes of a key and of staff with the scope `orders:admin`, the key on the server and staff on the
    /// operations `on`.
    fn secured_operations(on: &[&str]) -> String {
        let staff = "security: [{$ref: '#/components/securitySchemes/staff'}]";
        let mut text = secured(
            "[{$ref: '#/components/securitySchemes/key'}]",
            "{key: {type: httpApiKey, name: key, in: query}, staff: {type: oauth2, scopes: ['orders:admin'], \
             flows: {clientCredentials: {tokenUrl: 'https://shop.example.com/token', \
             availableScopes: {'orders:admin': Cancels orders}}}}}",
        );
        if on.contains(&"receiveSubscribe") {
            text = text.replace("receiveSubscribe:\n", &format!("receiveSubscribe:\n    {staff}\n"));
        }
        if on.contains(&"sendQuote") {
            text = text.replace("{action: send,", &format!("{{action: send, {staff},"));
        }
        text
    }

    /// The schemes of each alternative of `security`, with their scopes.
    fn alternatives(security: &[Vec<crate::requirement::Requirement>]) -> Vec<Vec<(&str, Vec<&str>)>> {
        security
            .iter()
            .map(|alt| alt.iter().map(|r| (r.scheme.as_str(), r.scopes.iter().map(String::as_str).collect())).collect())
            .collect()
    }

    /// The `security` that every operation lists joins that of the server: the handshake asks for both.
    #[test]
    fn a_handshake_asks_for_the_security_of_its_server_and_of_every_operation() {
        let (_, messaging, diags) = read(&secured_operations(&["receiveSubscribe", "sendQuote"]));
        assert!(diags.is_empty(), "{diags:?}");
        let [socket] = messaging.sockets.as_slice() else { panic!("{:?}", messaging.sockets) };
        assert_eq!(alternatives(&socket.security), [vec![("key", vec![]), ("staff", vec!["orders:admin"])]]);
    }

    /// The `security` of only some operations warns, and the handshake asks for that of the server.
    #[test]
    fn the_security_of_some_operations_warns() {
        let (_, messaging, diags) = read(&secured_operations(&["receiveSubscribe"]));
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/operations/receiveSubscribe/security"]);
        assert_eq!(alternatives(&messaging.sockets[0].security), [vec![("key", vec![])]]);
    }

    /// A credential that no HTTP request carries warns and leaves the handshake without it.
    #[test]
    fn a_scheme_that_no_handshake_carries_warns() {
        let text = secured("[{$ref: '#/components/securitySchemes/broker'}]", "{broker: {type: userPassword}}");
        let (_, messaging, diags) = read(&text);
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/components/securitySchemes/broker", "/servers/live/security"]);
        assert!(messaging.sockets[0].security.is_empty());
    }

    /// Without the server's `security` the handshake asks for that of its operations when they all list the same, and
    /// warns at each when they differ.
    #[test]
    fn operations_of_one_connection_share_their_security() {
        let schemes = "{key: {type: httpApiKey, name: key, in: header}, token: {type: http, scheme: bearer}}";
        let at = |op: &str, scheme: &str| {
            (
                format!("{op}:\n    action"),
                format!("{op}:\n    security: [{{$ref: '#/components/securitySchemes/{scheme}'}}]\n    action"),
            )
        };
        let shared = ORDERS.replace("components:\n", &format!("components:\n  securitySchemes: {schemes}\n")).replace(
            "sendQuote: {action: send,",
            "sendQuote: {security: [{$ref: '#/components/securitySchemes/key'}], action: send,",
        );
        let (from, to) = at("receiveSubscribe", "key");
        let (_, messaging, diags) = read(&shared.replace(&from, &to));
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(messaging.sockets[0].security[0][0].scheme, "key");
        let (from, to) = at("receiveSubscribe", "token");
        let (_, messaging, diags) = read(&shared.replace(&from, &to));
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/operations/receiveSubscribe/security", "/operations/sendQuote/security"]);
        assert!(messaging.sockets[0].security.is_empty());
    }

    /// Returns the IR of `text` and its diagnostics.
    fn ir(text: &str) -> (crate::ir::Api, Diagnostics) {
        let read = |_: &std::path::Path| Ok(text.to_owned());
        let loaded = crate::load::load_paths_with(&[std::path::PathBuf::from("orders.yaml")], &[], &read);
        let mut diags = loaded.diagnostics.clone();
        let opts = crate::emit::Options::default();
        let api = crate::generate::build_ir(&loaded.doc().unwrap(), false, &opts, &mut diags);
        (api, diags)
    }

    /// The handshake has a parameter per address parameter and per property of its query and headers. One that has
    /// the name of another gets a number, as the parameters of an operation do: the shortest wire name, then the first
    /// in text order, keeps it.
    #[test]
    fn a_parameter_with_the_name_of_another_is_numbered() {
        let text = ORDERS.replace("address: /v1/orders", "address: /v1/{locale}/orders").replace(
            "query: {type: object,",
            "headers: {type: object, properties: {Locale: {type: string}}}, query: {type: object,",
        );
        let (api, diags) = ir(&text);
        assert!(diags.iter().all(|d| !d.pointer.as_str().starts_with("/components/pathItems")), "{diags:?}");
        let [handshake] = api.http.handshakes.as_slice() else { panic!("{:?}", api.http.handshakes) };
        let names: Vec<(String, &str)> = handshake.params.iter().map(|p| (p.name.snake(), p.wire.as_str())).collect();
        let expected = [("locale2", "locale"), ("locale3", "locale"), ("locale", "Locale")];
        assert_eq!(names, expected.map(|(n, w)| (n.to_owned(), w)));
    }

    /// Returns `ORDERS` with the address parameter `{region}` of `parameter` on both channels.
    fn regional(parameter: &str) -> String {
        let declared = format!("address: /v1/{{region}}/orders\n    parameters: {{region: {parameter}}}");
        ORDERS
            .replacen("address: /v1/orders", &declared, 1)
            .replace("address: /v1/orders", "address: /v1/{region}/orders")
    }

    /// An address parameter keeps its `default`, which a client may leave it at. One without a `default` has none.
    #[test]
    fn an_address_parameter_keeps_its_default() {
        let text =
            regional("{enum: [eu, us], default: eu}").replace("/v1/{region}/orders", "/v1/{region}/{shop}/orders");
        let (api, _) = ir(&text);
        let default =
            |wire: &str| api.http.handshakes[0].params.iter().find(|p| p.wire == wire).unwrap().default.clone();
        assert_eq!(default("region"), Some(json!("eu")));
        assert_eq!(default("shop"), None);
    }

    /// A `default` outside the `enum` of its parameter fails at its pointer.
    #[test]
    fn a_default_outside_the_enum_fails() {
        let (_, _, diags) = read(&regional("{enum: [eu, us], default: apac}"));
        let failed: Vec<(&str, Level)> = diags.iter().map(|d| (d.pointer.as_str(), d.level)).collect();
        assert_eq!(failed, [("/channels/orders/parameters/region/default", Level::Error)]);
    }

    /// A query that is no object schema with properties fails at its pointer: no parameter would carry it.
    #[test]
    fn a_query_without_properties_fails() {
        let (_, _, diags) = read(
            &ORDERS.replace("query: {type: object, properties: {locale: {type: string}}}", "query: {type: string}"),
        );
        let failed: Vec<(&str, Level)> = diags.iter().map(|d| (d.pointer.as_str(), d.level)).collect();
        assert_eq!(failed, [("/channels/orders/bindings/ws/query", Level::Error)]);
    }

    /// A channel on a protocol that generates nothing warns once at the channel, when its code is generated.
    #[test]
    fn a_channel_on_another_protocol_warns_when_generated() {
        let text = r"
asyncapi: 3.1.0
info: {title: Stock, version: 1.0.0}
servers:
  broker: {host: broker.example.com, protocol: mqtt}
channels:
  levels: {address: levels, messages: {level: {payload: {type: integer}}}}
operations:
  sendLevel: {action: send, channel: {$ref: '#/channels/levels'}}
  receiveLevel: {action: receive, channel: {$ref: '#/channels/levels'}}
";
        let read = |_: &std::path::Path| Ok(text.to_owned());
        let path = std::path::PathBuf::from("stock.yaml");
        let generated = crate::generate::generate_from(&[path], &crate::emit::Options::default(), &read).unwrap();
        let warned: Vec<&str> = generated.diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(warned, ["channel `levels` runs on `mqtt`: Honig generates nothing for that protocol yet"]);
    }

    /// Returns the stock document whose one WebSocket channel is the target of `operations`, which list no `reply`.
    fn stock(operations: &str) -> String {
        format!(
            r"
asyncapi: 3.1.0
info: {{title: Stock, version: 1.0.0}}
servers:
  live: {{host: shop.example.com, protocol: wss}}
channels:
  stock: {{address: /stock, messages: {{level: {{payload: {{type: object}}}}}}}}
operations: {{{operations}}}
"
        )
    }

    /// Without a `reply` nothing shows the side of a socket that carries messages either way, which warns. A channel
    /// that carries none shows nothing to read either way.
    #[test]
    fn a_socket_without_replies_warns_when_it_carries_messages() {
        let warned = |operations: &str| {
            let (_, _, diags) = read(&stock(operations));
            diags.iter().any(|d| d.pointer.as_str() == "/operations")
        };
        assert!(warned("sendLevel: {action: send, channel: {$ref: '#/channels/stock'}}"));
        assert!(warned("receiveLevel: {action: receive, channel: {$ref: '#/channels/stock'}}"));
        assert!(!warned(""));
    }

    /// A socket on two servers whose `security` differs warns at the second: the handshake checks that of the first.
    #[test]
    fn servers_of_one_socket_with_different_security_warn() {
        let text = secured(
            "[{$ref: '#/components/securitySchemes/key'}]",
            "{key: {type: httpApiKey, name: key, in: query}, token: {type: http, scheme: bearer}}",
        )
        .replace(
            "servers:\n",
            "servers:\n  backup: {host: backup.shop.example.com, protocol: wss, pathname: /live, \
             security: [{$ref: '#/components/securitySchemes/token'}]}\n",
        );
        let (_, messaging, diags) = read(&text);
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/servers/live/security"]);
        assert_eq!(alternatives(&messaging.sockets[0].security), [vec![("token", vec![])]]);
    }

    /// A scheme that the server and every operation ask for is one requirement, with each of its scopes once.
    #[test]
    fn a_scheme_of_the_server_and_of_every_operation_lists_its_scopes_once() {
        let text = secured_operations(&["receiveSubscribe", "sendQuote"]).replace(
            "security: [{$ref: '#/components/securitySchemes/key'}],",
            "security: [{$ref: '#/components/securitySchemes/staff'}],",
        );
        let (_, messaging, diags) = read(&text);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(alternatives(&messaging.sockets[0].security), [vec![("staff", vec!["orders:admin"])]]);
    }

    /// A request whose answers are all JSON waits for their union. Answers of text and bytes come in frames of their
    /// own kind: no union.
    #[test]
    fn only_json_answers_are_the_union_of_a_reply() {
        let replies = |accepted: &str, receipt: &str| {
            let (openapi, _, _) = read(&format!(
                r"
asyncapi: 3.1.0
info: {{title: Orders, version: 1.0.0}}
servers:
  live: {{host: shop.example.com, protocol: wss}}
channels:
  orders:
    address: /orders
    messages:
      order: {{payload: {{type: object}}}}
      accepted: {{{accepted}payload: {{type: string}}}}
      receipt: {{{receipt}payload: {{type: string}}}}
operations:
  receiveOrder:
    action: receive
    channel: {{$ref: '#/channels/orders'}}
    messages: [{{$ref: '#/channels/orders/messages/order'}}]
    reply:
      messages: [{{$ref: '#/channels/orders/messages/accepted'}}, {{$ref: '#/channels/orders/messages/receipt'}}]
"
            ));
            let schemas = openapi.pointer("/components/schemas").unwrap().as_object().unwrap().clone();
            schemas.keys().filter(|k| k.ends_with("Reply")).cloned().collect::<Vec<_>>()
        };
        assert_eq!(replies("", "").len(), 1);
        assert!(replies("contentType: text/plain, ", "contentType: application/octet-stream, ").is_empty());
    }
}
