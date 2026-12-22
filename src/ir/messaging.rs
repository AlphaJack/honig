//! The channels of AsyncAPI descriptions and the WebSocket connections they open, whatever the version they are
//! written in.

use honig::http::StatusCode;
use serde_json::{Map, Value};

use crate::json::Pointer;

/// The channels of a description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Messaging {
    /// Every channel, whatever its protocol.
    pub channels: Vec<Channel>,
    /// The WebSocket connections the channels open.
    pub sockets: Vec<Socket>,
    /// The `OpenAPI` operations that the HTTP channels became.
    pub operations: Vec<Placed>,
}

impl Messaging {
    /// Returns the messages of every channel. Channels share a message.
    pub(crate) fn messages(&self) -> impl Iterator<Item = &Message> {
        self.channels.iter().flat_map(|c| c.sends.iter().chain(&c.receives))
    }
}

/// An `OpenAPI` operation that an HTTP channel became, and the AsyncAPI operation that it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    /// The `OpenAPI` operation, under `paths`.
    pub at: Pointer,
    /// The AsyncAPI operation.
    pub source: Pointer,
    /// The messages that its request carries.
    pub requests: Vec<Pointer>,
    /// The messages that its `200` response carries.
    pub replies: Vec<Pointer>,
    /// The description the AsyncAPI operation is written in, when it is one of several.
    pub file: Option<Box<str>>,
}

/// A channel: the messages that go over one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Channel {
    /// The key of the channel under `channels` as a name of `components/schemas`, numbered when an
    /// earlier channel has that name. The names of its schemas start with it.
    pub key: String,
    /// Where the channel is in the document.
    pub pointer: Pointer,
    /// Its address as a path from `/`, with `{parameter}` templates. `None` when it is unknown or dynamic.
    pub address: Option<String>,
    /// The servers it runs on: those it lists, or every server when it lists none.
    pub servers: Vec<Server>,
    /// Its `bindings`, each binding's reference followed.
    pub bindings: Value,
    /// Its `parameters`, each reference followed.
    pub parameters: Map<String, Value>,
    /// The messages the application sends.
    pub sends: Vec<Message>,
    /// The messages the application receives.
    pub receives: Vec<Message>,
    /// Each request with the messages that answer it.
    pub replies: Vec<Reply>,
    /// Its operations, in document order.
    pub operations: Vec<Operation>,
}

impl Channel {
    /// Does it run on a WebSocket server?
    pub(crate) fn on_websocket(&self) -> bool {
        self.servers.iter().any(Server::is_websocket)
    }
}

/// A `security` list: any one of its schemes lets a client in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Security {
    /// Where it is.
    pub pointer: Pointer,
    /// Each scheme that a handshake can carry, by its key under `components/securitySchemes`, with the scopes that
    /// it asks for. A scheme that no HTTP request carries is left out, with a warning.
    pub schemes: Vec<(String, Vec<String>)>,
}

/// An operation of a channel: its key under `operations` and what it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Operation {
    /// Its key under `operations`.
    pub key: String,
    /// Its `summary`.
    pub summary: Option<String>,
    /// Its `description`.
    pub description: Option<String>,
    /// The `name` of each of its `tags`.
    pub tags: Vec<String>,
    /// Its `externalDocs`, its reference followed.
    pub external_docs: Option<Value>,
    /// The application receives its messages. Else it sends them.
    pub receives: bool,
    /// The schemas of its messages.
    pub messages: Vec<String>,
    /// Its `http` binding, its reference followed: `method` and `query`.
    pub http: Option<Value>,
    /// It has a `reply`.
    pub reply: bool,
    /// Its `security`, when its channel runs on a server that carries requests and it lists any.
    pub security: Option<Security>,
}

impl Operation {
    /// Returns its `summary` or else its `description`.
    pub(crate) fn doc(&self) -> Option<&str> {
        self.summary.as_deref().or(self.description.as_deref())
    }
}

/// A server a channel runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    /// Its key under `servers`.
    pub key: String,
    /// Its `protocol`, lowercase.
    pub protocol: String,
    /// Its `host`, with the port when it has one.
    pub host: String,
    /// Its `pathname`, empty when it has none.
    pub pathname: String,
    /// Its `variables`, each reference followed.
    pub variables: Map<String, Value>,
    /// Its `security`, when it is an HTTP or WebSocket server and lists any.
    pub security: Option<Security>,
}

/// The protocols of WebSocket servers.
pub(crate) const PROTOCOLS: [&str; 2] = ["ws", "wss"];

/// The protocols of HTTP servers.
pub(crate) const HTTP_PROTOCOLS: [&str; 2] = ["http", "https"];

impl Server {
    /// Does it carry WebSockets?
    pub(crate) fn is_websocket(&self) -> bool {
        PROTOCOLS.contains(&self.protocol.as_str())
    }

    /// Does it carry HTTP requests?
    pub(crate) fn is_http(&self) -> bool {
        HTTP_PROTOCOLS.contains(&self.protocol.as_str())
    }

    /// Does Honig generate its channels?
    pub(crate) fn is_generated(&self) -> bool {
        self.is_websocket() || self.is_http()
    }
}

/// A message of a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    /// Its name, and for a JSON message the name of its payload's schema under `components/schemas`.
    pub schema: String,
    /// How its payload is encoded.
    pub kind: Kind,
    /// Its `contentType`, or the document's `defaultContentType`, or `application/json`.
    pub media: String,
    /// The pointer into the payload that its correlation ID is at.
    pub correlation: Option<String>,
    /// Where the message is in the document.
    pub pointer: Pointer,
    /// Where its `headers` are, when it has them, and their schema.
    pub headers: Option<(Pointer, Value)>,
    /// The `statusCode` of its `http` binding.
    pub status: Option<StatusCode>,
    /// Where the `headers` of its `http` binding are, when it has them, and their schema.
    pub http_headers: Option<(Pointer, Value)>,
    /// Where its payload is written, when Honig moved it under `components/schemas`.
    pub payload: Option<Pointer>,
    /// The payload of each of its `examples`, with where it is written.
    pub examples: Vec<(Pointer, Value)>,
    /// The value of each header of each of its `examples` by its name, with where it is written.
    pub header_examples: Vec<(Pointer, String, Value)>,
    /// The description it is written in, when it is one of several.
    pub file: Option<Box<str>>,
}

/// How a payload is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// JSON.
    Json,
    /// Text: a `text/*` media type.
    Text,
    /// Bytes: any other media type.
    Binary,
}

/// A request and the messages that answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    /// The schema of the request.
    pub request: String,
    /// The schemas of the answers.
    pub answers: Vec<String>,
    /// The application sends the request and its peer answers. Else the peer asks.
    pub asks: bool,
}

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
