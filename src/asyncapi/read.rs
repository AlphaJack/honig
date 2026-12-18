//! AsyncAPI 3 documents: every channel as a [`Channel`] and the payloads as `OpenAPI` schemas.
//!
//! A document becomes an `OpenAPI` 3.2 document with no paths. Each JSON payload is a schema under
//! `components/schemas`, named after its message, so the types of payloads build as every other schema does. Each
//! channel keeps its servers, its bindings and its messages by direction, whatever its protocol: the module of a
//! protocol (`ws`) decides what it generates.

use honig::http::StatusCode;
use serde_json::{Map, Value, json};

use crate::diag::Diagnostics;
use crate::json::{Fields, Keyword, Member, Pointer, join, referred_component, unescape_token};
use crate::upgrade::{Move, moved};

/// A channel: the messages that go over one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Channel {
    /// The key of the channel under `channels` as a name of `components/schemas` ([`schema_name`]), numbered when an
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

/// Returns whether `doc` is an AsyncAPI document.
pub(crate) fn is_asyncapi(doc: &Value) -> bool {
    doc.has(Member::AsyncApi)
}

/// Returns `doc` as an `OpenAPI` 3.2 document, its channels and the values that each step of its upgrade to 3.0 moved.
/// `None` when Honig reads no document of its version.
pub(crate) fn read(doc: &Value, diags: &mut Diagnostics) -> Option<(Value, Vec<Channel>, Vec<Vec<Move>>)> {
    let (upgraded, steps) = super::upgrade::to_v3(doc, diags)?;
    let doc: &Value = &upgraded;
    let mut reader =
        Reader { doc, schemas: Map::new(), schemes: Map::new(), servers: std::collections::BTreeMap::new(), diags };
    for (name, schema) in crate::json::members(doc.pointer("/components").unwrap_or(&Value::Null), Member::Schemas) {
        let at = join(&Pointer::from_escaped("/components/schemas"), name);
        let schema = schema_2020(schema, &at, reader.diags);
        reader.schemas.insert(name.clone(), schema);
    }
    let mut channels = vec![];
    for (key, channel) in crate::json::members(doc, Member::Channels) {
        if let Some(mut channel) = reader.channel(key, channel) {
            let (name, mut n) = (schema_name(key), 1);
            channel.key.clone_from(&name);
            while channels.iter().any(|c: &Channel| c.key == channel.key) {
                n += 1;
                channel.key = format!("{name}{n}");
            }
            channels.push(channel);
        }
    }
    let mut info = doc.keyword(Member::Info).cloned().unwrap_or_else(|| json!({}));
    if let Some(info) = info.as_object_mut() {
        let kept = [
            Member::Title,
            Member::Version,
            Member::Description,
            Member::Contact,
            Member::License,
            Member::TermsOfService,
        ];
        info.retain(|k, _| Member::of(k).is_some_and(|m| kept.contains(&m)));
    }
    let openapi = json!({
        Member::OpenApi.as_str(): "3.2.0",
        Member::Info.as_str(): info,
        Member::Paths.as_str(): {},
        Member::Components.as_str(): {
            Member::Schemas.as_str(): reader.schemas,
            Member::SecuritySchemes.as_str(): reader.schemes,
        },
    });
    Some((openapi, channels, steps))
}

/// Returns the `OpenAPI` security scheme of the AsyncAPI one `scheme`: an HTTP header, query parameter or cookie.
/// `None` for a credential that no HTTP request carries, such as a broker's user and password.
fn http_scheme(scheme: &Value) -> Option<Value> {
    let mut out = Map::new();
    let kind = match scheme.keyword(Member::Type).and_then(Value::as_str)? {
        "httpApiKey" => {
            out.insert(Member::Name.as_str().to_owned(), scheme.keyword(Member::Name)?.clone());
            out.insert(Member::In.as_str().to_owned(), scheme.keyword(Member::In)?.clone());
            "apiKey"
        }
        "http" => {
            out.insert(Member::Scheme.as_str().to_owned(), scheme.keyword(Member::Scheme)?.clone());
            "http"
        }
        "oauth2" => {
            let mut flows = scheme.keyword(Member::Flows)?.clone();
            for flow in flows.as_object_mut()?.values_mut().filter_map(Value::as_object_mut) {
                let scopes = flow.remove(Member::AvailableScopes.as_str()).unwrap_or_else(|| json!({}));
                flow.insert(Member::Scopes.as_str().to_owned(), scopes);
            }
            out.insert(Member::Flows.as_str().to_owned(), flows);
            "oauth2"
        }
        "openIdConnect" => {
            out.insert(Member::OpenIdConnectUrl.as_str().to_owned(), scheme.keyword(Member::OpenIdConnectUrl)?.clone());
            "openIdConnect"
        }
        _ => return None,
    };
    out.insert(Member::Type.as_str().to_owned(), json!(kind));
    for key in [Member::Description, Member::BearerFormat] {
        if let Some(v) = scheme.keyword(key) {
            out.insert(key.as_str().to_owned(), v.clone());
        }
    }
    Some(Value::Object(out))
}

/// The `$ref`s followed before giving up: a chain may loop.
const MAX_REF_HOPS: usize = 32;

/// Reads one document.
struct Reader<'d, 'g> {
    doc: &'d Value,
    /// The schemas the `OpenAPI` document gets.
    schemas: Map<String, Value>,
    /// The security schemes the `OpenAPI` document gets: those a `security` list refers to.
    schemes: Map<String, Value>,
    /// Each server read so far, by its pointer: channels share them.
    servers: std::collections::BTreeMap<Pointer, Server>,
    diags: &'g mut Diagnostics,
}

impl Reader<'_, '_> {
    /// Returns the `security` list `list` at `at`, `None` when it lists none. Each scheme is one of
    /// `components/securitySchemes`, by `$ref` or as a copy of it with its own `scopes`, which the `OpenAPI` document
    /// gets as the scheme of the same HTTP credential.
    fn security(&mut self, list: &Value, at: &Pointer) -> Option<Security> {
        let list = list.as_array().filter(|l| !l.is_empty())?;
        let mut schemes = vec![];
        for (i, item) in list.iter().enumerate() {
            let item_at = join(at, &i.to_string());
            let name = item
                .keyword(Member::Ref)
                .and_then(Value::as_str)
                .and_then(|r| referred_component(r, Member::SecuritySchemes))
                .or_else(|| self.component_of(item));
            let Some(name) = name else {
                self.diags.warning(
                    item_at,
                    "a handshake checks the schemes of `components/securitySchemes` by name: refer to this one from \
                     there, else it is left out",
                );
                continue;
            };
            let Some((scheme, scheme_at)) = self.resolve(item, &item_at) else { continue };
            let Some(openapi) = http_scheme(&scheme) else {
                let kind = scheme.keyword(Member::Type).and_then(Value::as_str).unwrap_or_default();
                self.diags.warning(
                    scheme_at,
                    format!(
                        "a WebSocket handshake is an HTTP request, which carries no `{kind}` credential: it is left out"
                    ),
                );
                continue;
            };
            let scopes =
                crate::json::array(&scheme, Member::Scopes).filter_map(Value::as_str).map(str::to_owned).collect();
            self.schemes.insert(name.clone(), openapi);
            schemes.push((name, scopes));
        }
        Some(Security { pointer: at.clone(), schemes })
    }

    /// Returns the key of the `components/securitySchemes` entry that `scheme` is a copy of: they differ in their
    /// `scopes` at most.
    fn component_of(&self, scheme: &Value) -> Option<String> {
        let without_scopes = |scheme: &Value| {
            let mut scheme = scheme.as_object()?.clone();
            scheme.remove(Member::Scopes.as_str());
            Some(scheme)
        };
        let inline = without_scopes(scheme)?;
        let components = self.doc.pointer("/components/securitySchemes")?.as_object()?;
        components.iter().find(|(_, c)| without_scopes(c).as_ref() == Some(&inline)).map(|(name, _)| name.clone())
    }

    /// Returns the value `value` refers to, followed through every `$ref`, with its pointer.
    fn resolve(&mut self, value: &Value, at: &Pointer) -> Option<(Value, Pointer)> {
        let (mut value, mut at) = (value.clone(), at.clone());
        for _ in 0..MAX_REF_HOPS {
            let Some(reference) = value.keyword(Member::Ref).and_then(Value::as_str) else {
                return Some((value, at));
            };
            let Some(pointer) = reference.strip_prefix('#') else {
                self.diags.error(
                    join(&at, Member::Ref.as_str()),
                    format!(
                        "`{reference}` is not loaded: Honig loads files, and `http(s)` URLs with the `remote-refs` feature"
                    ),
                );
                return None;
            };
            let Some(target) = self.doc.pointer(pointer) else {
                self.diags.error(join(&at, Member::Ref.as_str()), format!("`{reference}` does not resolve"));
                return None;
            };
            (value, at) = (target.clone(), Pointer::from_escaped(pointer));
        }
        self.diags.error(at, "the references go round in a loop");
        None
    }

    /// Returns `object` at `at` with its `traits` merged in (AsyncAPI 3.1 "Traits Merge Mechanism"): each trait in
    /// order by JSON Merge Patch (RFC 7386), and no trait over a field of the object itself.
    fn with_traits(&mut self, object: Value, at: &Pointer) -> Value {
        let Some(Value::Array(traits)) = object.keyword(Member::Traits) else { return object };
        let mut merged = json!({});
        for (i, t) in traits.iter().enumerate() {
            if let Some((t, _)) = self.resolve(t, &join(&join(at, Member::Traits.as_str()), &i.to_string())) {
                merge_patch(&mut merged, &t);
            }
        }
        let mut own = object;
        if let Some(own) = own.as_object_mut() {
            own.remove(Member::Traits.as_str());
        }
        merge_patch(&mut merged, &own);
        merged
    }

    /// Returns the servers `channel` at `at` runs on: those it lists, or every server when it lists none.
    fn servers(&mut self, channel: &Value, at: &Pointer) -> Vec<Server> {
        let listed: Vec<(Value, Pointer)> = match channel.keyword(Member::Servers).and_then(Value::as_array) {
            Some(listed) => listed
                .iter()
                .enumerate()
                .map(|(i, s)| (s.clone(), join(&join(at, Member::Servers.as_str()), &i.to_string())))
                .collect(),
            None => crate::json::members(self.doc, Member::Servers)
                .map(|(k, s)| (s.clone(), join(&Pointer::from_escaped("/servers"), k)))
                .collect(),
        };
        let mut servers = vec![];
        for (s, s_at) in listed {
            let Some((s, s_at)) = self.resolve(&s, &s_at) else { continue };
            if let Some(read) = self.servers.get(&s_at) {
                servers.push(read.clone());
                continue;
            }
            let key = s_at.as_str().strip_prefix("/servers/").map(unescape_token).unwrap_or_default();
            let protocol = s.keyword(Member::Protocol).and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
            let requests = PROTOCOLS.contains(&protocol.as_str()) || HTTP_PROTOCOLS.contains(&protocol.as_str());
            let security = s
                .keyword(Member::Security)
                .filter(|_| requests)
                .and_then(|l| self.security(l, &join(&s_at, Member::Security.as_str())));
            let text = |key: Member| s.keyword(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let (host, pathname) = (text(Member::Host), text(Member::Pathname));
            let mut variables = Map::new();
            for (name, v) in crate::json::members(&s, Member::Variables) {
                if let Some((v, _)) = self.resolve(v, &join(&join(&s_at, Member::Variables.as_str()), name)) {
                    variables.insert(name.clone(), v);
                }
            }
            let server = Server { key, protocol, host, pathname, variables, security };
            self.servers.insert(s_at, server.clone());
            servers.push(server);
        }
        servers
    }

    /// Returns the channel `key`.
    fn channel(&mut self, key: &str, channel: &Value) -> Option<Channel> {
        let at = join(&Pointer::from_escaped("/channels"), key);
        let (channel, at) = self.resolve(channel, &at)?;
        let mut bindings = channel.keyword(Member::Bindings).cloned().unwrap_or(Value::Null);
        if let Some((resolved, _)) = self.resolve(&bindings, &join(&at, Member::Bindings.as_str())) {
            bindings = resolved;
        }
        if let Some(each) = bindings.as_object_mut() {
            for (protocol, binding) in each.iter_mut() {
                if let Some((resolved, _)) =
                    self.resolve(binding, &join(&join(&at, Member::Bindings.as_str()), protocol))
                {
                    *binding = resolved;
                }
            }
        }
        let parameters = crate::json::members(&channel, Member::Parameters)
            .filter_map(|(name, p)| {
                let (parameter, parameter_at) =
                    self.resolve(p, &join(&join(&at, Member::Parameters.as_str()), name))?;
                if parameter.has(Member::Location) {
                    self.diags.warning(
                        join(&parameter_at, Member::Location.as_str()),
                        "the caller fills in an address parameter: the value at its `location` is left out",
                    );
                }
                Some((name.clone(), parameter))
            })
            .collect();
        let mut read = Channel {
            key: key.to_owned(),
            pointer: at.clone(),
            address: channel
                .keyword(Member::Address)
                .and_then(Value::as_str)
                .map(|a| crate::validate::path_template::percent_encoded(&format!("/{}", a.trim_start_matches('/')))),
            servers: self.servers(&channel, &at),
            bindings,
            parameters,
            sends: vec![],
            receives: vec![],
            replies: vec![],
            operations: vec![],
        };
        for (op_at, op) in self.operations_of(&at) {
            self.operation(&mut read, &op, &op_at);
        }
        Some(read)
    }

    /// Returns the operations whose channel is at `at`, each with its pointer and its traits merged in.
    fn operations_of(&mut self, at: &Pointer) -> Vec<(Pointer, Value)> {
        let doc = self.doc;
        let ops: Vec<(Value, Pointer)> = crate::json::members(doc, Member::Operations)
            .filter_map(|(k, op)| self.resolve(op, &join(&Pointer::from_escaped("/operations"), k)))
            .filter(|(op, _)| {
                op.pointer("/channel/$ref")
                    .and_then(Value::as_str)
                    .is_some_and(|r| r.strip_prefix('#') == Some(at.as_str()))
            })
            .collect();
        ops.into_iter().map(|(op, op_at)| (op_at.clone(), self.with_traits(op, &op_at))).collect()
    }

    /// Adds the messages of the operation `op` at `at` to `channel`.
    fn operation(&mut self, channel: &mut Channel, op: &Value, at: &Pointer) {
        let receives = match op.keyword(Member::Action).and_then(Value::as_str) {
            Some("receive") => true,
            Some("send") => false,
            other => {
                self.diags.error(
                    join(at, Member::Action.as_str()),
                    format!("`action` is `send` or `receive`, not {other:?}"),
                );
                return;
            }
        };
        let requests = channel.servers.iter().any(Server::is_generated);
        let security = op
            .keyword(Member::Security)
            .filter(|_| requests)
            .and_then(|l| self.security(l, &join(at, Member::Security.as_str())));
        let messages =
            self.messages(op.keyword(Member::Messages), &join(at, Member::Messages.as_str()), &channel.pointer);
        let answers = match op.keyword(Member::Reply) {
            Some(reply) => match self.resolve(reply, &join(at, Member::Reply.as_str())) {
                Some((reply, reply_at)) => {
                    if reply.has(Member::Address) {
                        self.diags.warning(
                            join(&reply_at, Member::Address.as_str()),
                            "a reply goes back over the connection of its request: its `address` is left out",
                        );
                    }
                    let over = reply.pointer("/channel/$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix('#'));
                    let over = over.map_or_else(|| channel.pointer.clone(), Pointer::from_escaped);
                    self.messages(reply.keyword(Member::Messages), &join(&reply_at, Member::Messages.as_str()), &over)
                }
                None => vec![],
            },
            None => vec![],
        };
        let (requests, replies) = if receives {
            (&mut channel.receives, &mut channel.sends)
        } else {
            (&mut channel.sends, &mut channel.receives)
        };
        for m in &messages {
            if !requests.contains(m) {
                requests.push(m.clone());
            }
        }
        for m in &answers {
            if !replies.contains(m) {
                replies.push(m.clone());
            }
        }
        channel.operations.push(Operation {
            key: at.last_token(),
            summary: crate::json::string(op, Member::Summary),
            description: crate::json::string(op, Member::Description),
            tags: self.tags(op, at),
            external_docs: op
                .keyword(Member::ExternalDocs)
                .and_then(|d| self.resolve(d, &join(at, Member::ExternalDocs.as_str())))
                .map(|(d, _)| d),
            receives,
            reply: op.has(Member::Reply),
            security,
            messages: messages.iter().map(|m| m.schema.clone()).collect(),
            http: op.pointer("/bindings/http").and_then(|b| {
                Some(self.resolve(b, &join(&join(at, Member::Bindings.as_str()), Member::Http.as_str()))?.0)
            }),
        });
        if !answers.is_empty() {
            for m in &messages {
                channel.replies.push(Reply {
                    request: m.schema.clone(),
                    answers: answers.iter().map(|a| a.schema.clone()).collect(),
                    asks: !receives,
                });
            }
        }
    }

    /// Returns the `name` of each of the `tags` of the operation `op` at `at`, their references followed.
    fn tags(&mut self, op: &Value, at: &Pointer) -> Vec<String> {
        crate::json::items(op.keyword(Member::Tags))
            .filter_map(|(i, t)| self.resolve(t, &join(&join(at, Member::Tags.as_str()), &i.to_string())))
            .filter_map(|(t, _)| crate::json::string(&t, Member::Name))
            .collect()
    }

    /// Returns the messages `refs` lists, or every message of the channel at `channel` when it lists none.
    fn messages(&mut self, refs: Option<&Value>, at: &Pointer, channel: &Pointer) -> Vec<Message> {
        let listed: Vec<(Value, Pointer)> = match refs.and_then(Value::as_array) {
            Some(refs) => refs.iter().enumerate().map(|(i, r)| (r.clone(), join(at, &i.to_string()))).collect(),
            None => crate::json::members(self.doc.pointer(channel.as_str()).unwrap_or(&Value::Null), Member::Messages)
                .map(|(k, m)| (m.clone(), join(&join(channel, Member::Messages.as_str()), k)))
                .collect(),
        };
        listed.into_iter().filter_map(|(m, m_at)| self.message(&m, &m_at)).collect()
    }

    /// Returns the message at `at`, its traits merged in and its JSON payload added to the schemas.
    fn message(&mut self, message: &Value, at: &Pointer) -> Option<Message> {
        let (message, at) = self.resolve(message, at)?;
        let message = self.with_traits(message, &at);
        let name = message_name(&at);
        let content = message
            .keyword(Member::ContentType)
            .or_else(|| self.doc.keyword(Member::DefaultContentType))
            .and_then(Value::as_str)
            .unwrap_or("application/json");
        let (kind, media) = (kind_of(content), content.to_owned());
        let headers = message.keyword(Member::Headers).map(|h| {
            let at = join(&at, Member::Headers.as_str());
            let schema = self.payload(h, &at);
            (at, schema)
        });
        let (status, http_headers) = self.http_binding(&message, &at);
        let correlation = self.correlation(&message, &at);
        let examples = crate::json::array(&message, Member::Examples)
            .enumerate()
            .filter_map(|(i, e)| {
                Some((
                    join(&join(&join(&at, Member::Examples.as_str()), &i.to_string()), Member::Payload.as_str()),
                    e.keyword(Member::Payload)?.clone(),
                ))
            })
            .collect();
        let mut header_examples = vec![];
        for (i, e) in crate::json::array(&message, Member::Examples).enumerate() {
            let at = join(&join(&join(&at, Member::Examples.as_str()), &i.to_string()), Member::Headers.as_str());
            for (name, v) in crate::json::members(e, Member::Headers) {
                header_examples.push((join(&at, name), name.clone(), v.clone()));
            }
        }
        let read = |schema, payload| Message {
            schema,
            kind,
            media: media.clone(),
            status,
            http_headers,
            correlation,
            pointer: at.clone(),
            headers,
            payload,
            examples,
            header_examples,
            file: None,
        };
        if kind != Kind::Json {
            return Some(read(name, None));
        }
        let payload = message.keyword(Member::Payload).cloned().unwrap_or_else(|| json!({}));
        if let Some(target) =
            payload.keyword(Member::Ref).and_then(Value::as_str).and_then(|r| referred_component(r, Member::Schemas))
        {
            return Some(read(target, None));
        }
        let schema = self.payload(&payload, &join(&at, Member::Payload.as_str()));
        // A schema of the message's name may be another: the payload then takes the next free number.
        let (mut unique, mut n) = (name.clone(), 1);
        while self.schemas.get(&unique).is_some_and(|taken| *taken != schema) {
            n += 1;
            unique = format!("{name}{n}");
        }
        self.schemas.insert(unique.clone(), schema);
        Some(read(unique, Some(join(&at, Member::Payload.as_str()))))
    }

    /// Returns the payload at `at` as a JSON Schema 2020-12 schema. A schema format Honig does not read warns, and its
    /// payload is any JSON value.
    fn payload(&mut self, payload: &Value, at: &Pointer) -> Value {
        let Some(format) = payload.keyword(Member::SchemaFormat).and_then(Value::as_str) else {
            return schema_2020(payload, at, self.diags);
        };
        let schema = payload.keyword(Member::Schema).cloned().unwrap_or_else(|| json!({}));
        match format_of(format) {
            Some(Format::JsonSchema) => schema_2020(&schema, &join(at, Member::Schema.as_str()), self.diags),
            Some(Format::OpenApi30) => openapi_30(&schema, self.diags),
            None => {
                self.diags.warning(
                    join(at, Member::SchemaFormat.as_str()),
                    format!("Honig reads no `{format}` schemas: this payload is any JSON value"),
                );
                json!({})
            }
        }
    }

    /// Returns the `statusCode` and the `headers` of the `http` binding of `message` at `at`.
    fn http_binding(&mut self, message: &Value, at: &Pointer) -> (Option<StatusCode>, Option<(Pointer, Value)>) {
        let at = join(&join(at, Member::Bindings.as_str()), Member::Http.as_str());
        let Some((binding, at)) = message.pointer("/bindings/http").and_then(|b| self.resolve(b, &at)) else {
            return (None, None);
        };
        let status = binding.keyword(Member::StatusCode).and_then(|code| {
            let status = code.as_u64().and_then(|c| StatusCode::from_u16(u16::try_from(c).ok()?).ok()).filter(|s| {
                s.is_informational()
                    || s.is_success()
                    || s.is_redirection()
                    || s.is_client_error()
                    || s.is_server_error()
            });
            if status.is_none() {
                self.diags.error(
                    join(&at, Member::StatusCode.as_str()),
                    format!("`{code}` is no HTTP status code of RFC 9110: write a number of the classes 1xx to 5xx"),
                );
            }
            status
        });
        let headers = binding.keyword(Member::Headers).map(|h| {
            let at = join(&at, Member::Headers.as_str());
            (at.clone(), schema_2020(h, &at, self.diags))
        });
        (status, headers)
    }

    /// Returns the pointer into the payload of `message`'s correlation ID.
    fn correlation(&mut self, message: &Value, at: &Pointer) -> Option<String> {
        let id = message.keyword(Member::CorrelationId)?;
        let (id, id_at) = self.resolve(id, &join(at, Member::CorrelationId.as_str()))?;
        let location = id.keyword(Member::Location).and_then(Value::as_str)?;
        if let Some(pointer) = location.strip_prefix("$message.payload#") {
            return Some(pointer.to_owned());
        }
        self.diags.warning(
            join(&id_at, Member::Location.as_str()),
            format!("Honig matches replies by a correlation ID in the payload, not at `{location}`"),
        );
        None
    }
}

/// A schema format Honig reads (AsyncAPI 3.1 "Schema formats table").
enum Format {
    /// The AsyncAPI Schema Object or JSON Schema.
    JsonSchema,
    /// The `OpenAPI` 3.0 Schema Object.
    OpenApi30,
}

/// Returns the format `format` names, whatever its `+json` or `+yaml` suffix and its parameters.
fn format_of(format: &str) -> Option<Format> {
    let essence = format.split(';').next().unwrap_or(format).trim().to_ascii_lowercase();
    let essence = essence.strip_suffix("+json").or_else(|| essence.strip_suffix("+yaml")).unwrap_or(&essence);
    match essence {
        "application/vnd.aai.asyncapi" | "application/schema" => Some(Format::JsonSchema),
        "application/vnd.oai.openapi" => Some(Format::OpenApi30),
        _ => None,
    }
}

/// The name of the one schema of the document that [`openapi_30`] upgrades.
const WRAPPED: &str = "payload";

/// Returns the `OpenAPI` 3.0 schema `schema` as JSON Schema 2020-12, upgraded as a 3.0 document's schemas are.
fn openapi_30(schema: &Value, diags: &mut Diagnostics) -> Value {
    let doc = json!({
        Member::OpenApi.as_str(): "3.0.3",
        Member::Info.as_str(): { Member::Title.as_str(): "", Member::Version.as_str(): "" },
        Member::Paths.as_str(): {},
        Member::Components.as_str(): { Member::Schemas.as_str(): { WRAPPED: schema } },
    });
    crate::upgrade::to_v32(doc, diags)
        .and_then(|(d, _)| d.pointer(&format!("/components/schemas/{WRAPPED}")).cloned())
        .unwrap_or_else(|| json!({}))
}

/// Applies `patch` to `target` by JSON Merge Patch (RFC 7386).
fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        target.clone_from(patch);
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    if let Value::Object(target) = target {
        for (k, v) in patch {
            if v.is_null() {
                target.remove(k);
            } else {
                merge_patch(target.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
    }
}

/// Returns the name of the message at `at`: its key under `components/messages` or under its channel's `messages`, as a
/// name of `components/schemas`.
fn message_name(at: &Pointer) -> String {
    schema_name(&at.last_token())
}

/// Returns `key` as a name of `components/schemas`: each character outside `A-Za-z0-9.-_` as `_`.
fn schema_name(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '_' }).collect()
}

/// Returns how a payload of the media type `media` is encoded. The payload of a `text/event-stream` message is the
/// JSON `data` of one event.
fn kind_of(media: &str) -> Kind {
    let essence = media.split(';').next().unwrap_or(media).trim().to_ascii_lowercase();
    if essence == "application/json" || essence.ends_with("+json") || essence == "text/event-stream" {
        Kind::Json
    } else if essence.starts_with("text/") {
        Kind::Text
    } else {
        Kind::Binary
    }
}

/// Returns the AsyncAPI schema `schema` at `at` as a JSON Schema 2020-12 schema, its references moved to
/// `components/schemas`.
pub(crate) fn schema_2020(schema: &Value, at: &Pointer, diags: &mut Diagnostics) -> Value {
    let mut out = schema.clone();
    upgrade_schema(&mut out, at, "", diags);
    out
}

/// Rewrites `schema` from the AsyncAPI schema format (a JSON Schema draft-07 superset) to JSON Schema 2020-12.
/// `parent` is the key `schema` is under.
fn upgrade_schema(schema: &mut Value, at: &Pointer, parent: &str, diags: &mut Diagnostics) {
    match schema {
        Value::Object(obj) => {
            if let Some(Value::String(reference)) = obj.get_mut(Keyword::Ref.as_str()) {
                let target = reference.strip_prefix('#').map(Pointer::from_escaped).unwrap_or_default();
                let definitions = join(&Pointer::root(), Keyword::Definitions.as_str());
                let schemas = join(&join(&Pointer::root(), Member::Components.as_str()), Member::Schemas.as_str());
                if let Some(message) = target
                    .parent()
                    .filter(|_| target.last_token() == Member::Payload.as_str())
                    .and_then(|m| m.component_key(Member::Messages))
                {
                    *reference = format!("#{}", Pointer::component(Member::Schemas, &message));
                } else if let Some(defs) =
                    moved(&target, std::iter::once((&definitions, &join(&Pointer::root(), Keyword::Defs.as_str()))))
                {
                    *reference = format!("#{defs}");
                } else if !target.starts_with(&schemas) || target == schemas {
                    diags.warning(
                        join(at, Keyword::Ref.as_str()),
                        format!(
                            "Honig resolves schema references under `#/components/schemas` only, not `{reference}`"
                        ),
                    );
                }
            }
            if let Some(defs) = obj.remove(Keyword::Definitions.as_str()) {
                obj.entry(Keyword::Defs.as_str()).or_insert(defs);
            }
            if let Some(Value::Array(tuple)) = obj.keyword(Keyword::Items).cloned() {
                obj.insert(Keyword::PrefixItems.as_str().to_owned(), Value::Array(tuple));
                match obj.remove(Keyword::AdditionalItems.as_str()) {
                    Some(rest) => obj.insert(Keyword::Items.as_str().to_owned(), rest),
                    None => obj.remove(Keyword::Items.as_str()),
                };
            }
            if let Some(Value::Object(deps)) = obj.remove(Keyword::Dependencies.as_str()) {
                let (required, schemas): (Map<String, Value>, Map<String, Value>) =
                    deps.into_iter().partition(|(_, v)| v.is_array());
                if !required.is_empty() {
                    obj.insert(Keyword::DependentRequired.as_str().to_owned(), Value::Object(required));
                }
                if !schemas.is_empty() {
                    obj.insert(Keyword::DependentSchemas.as_str().to_owned(), Value::Object(schemas));
                }
            }
            for (k, v) in obj.iter_mut() {
                if !crate::json::is_data(parent, k) {
                    upgrade_schema(v, &join(at, k), k, diags);
                }
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter_mut().enumerate() {
                upgrade_schema(v, &join(at, &i.to_string()), parent, diags);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::{Kind, Reply, read};
    use crate::diag::Diagnostics;

    fn doc(text: &str) -> Value {
        crate::parse::parse_str(text).unwrap().0
    }

    /// A payload written inline under the name of another schema keeps both: the payload takes a number.
    #[test]
    fn an_inline_payload_keeps_a_schema_of_its_name() {
        let text = r"
asyncapi: 3.1.0
info: {title: Orders, version: 1.0.0}
channels:
  orders:
    address: /orders
    messages:
      Order: {payload: {type: object, properties: {id: {type: string}}}}
operations:
  sendOrder: {action: send, channel: {$ref: '#/channels/orders'}}
components:
  schemas:
    Order: {type: object, properties: {total: {type: number}}}
";
        let mut diags = Diagnostics::default();
        let (openapi, channels, _) = read(&doc(text), &mut diags).unwrap();
        let schemas = &openapi["components"]["schemas"];
        assert_eq!(schemas["Order"]["properties"]["total"]["type"], "number");
        assert_eq!(schemas["Order2"]["properties"]["id"]["type"], "string");
        assert_eq!(channels[0].sends[0].schema, "Order2");
    }

    /// The keys of channels and messages name schemas, so each character that a schema name cannot have is `_`. A
    /// channel whose name an earlier one has takes a number.
    #[test]
    fn keys_become_schema_names() {
        let text = r"
asyncapi: 3.1.0
info: {title: Orders, version: 1.0.0}
channels:
  orders/{region}:
    address: /orders/{region}
    messages:
      order{id}: {payload: {type: object}}
  orders_{region}: {address: /orders}
operations:
  sendOrder: {action: send, channel: {$ref: '#/channels/orders~1{region}'}}
";
        let mut diags = Diagnostics::default();
        let (openapi, channels, _) = read(&doc(text), &mut diags).unwrap();
        let keys: Vec<&str> = channels.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["orders__region_", "orders__region_2"]);
        assert_eq!(channels[0].sends[0].schema, "order_id_");
        assert!(openapi.pointer("/components/schemas/order_id_").is_some());
    }

    /// Every channel stays, whatever its protocol, with its servers, bindings and messages by direction.
    #[test]
    fn every_channel_is_read_on_every_protocol() {
        let text = r"
asyncapi: 3.1.0
info: {title: Stock, version: 1.0.0}
servers:
  broker: {host: broker.example.com, protocol: mqtt, pathname: /stock}
channels:
  levels:
    address: levels/{sku}
    messages: {level: {payload: {type: integer}}}
    bindings: {mqtt: {qos: 1}}
operations:
  sendLevel: {action: send, channel: {$ref: '#/channels/levels'}}
";
        let mut diags = Diagnostics::default();
        let (openapi, channels, _) = read(&doc(text), &mut diags).unwrap();
        let [levels] = channels.as_slice() else { panic!("{channels:?}") };
        assert_eq!(levels.address.as_deref(), Some("/levels/{sku}"));
        assert_eq!((levels.servers[0].protocol.as_str(), levels.servers[0].pathname.as_str()), ("mqtt", "/stock"));
        assert_eq!(levels.bindings, json!({"mqtt": {"qos": 1}}));
        assert_eq!(levels.sends[0].schema, "level");
        assert_eq!(openapi.pointer("/components/schemas/level"), Some(&json!({"type": "integer"})));
        assert!(diags.is_empty(), "{diags:?}");
    }

    /// A reply that names a channel takes its messages from it (AsyncAPI 3.1 Operation Reply Object).
    #[test]
    fn a_reply_takes_its_messages_from_its_channel() {
        let text = r"
asyncapi: 3.1.0
info: {title: Quotes, version: 1.0.0}
channels:
  ask: {address: /, messages: {quoteRequest: {payload: {type: object}}}}
  answer: {address: /, messages: {quote: {payload: {type: object}}}}
operations:
  receiveQuoteRequest:
    action: receive
    channel: {$ref: '#/channels/ask'}
    reply: {channel: {$ref: '#/channels/answer'}}
";
        let mut diags = Diagnostics::default();
        let (_, channels, _) = read(&doc(text), &mut diags).unwrap();
        let reply = Reply { request: "quoteRequest".into(), answers: vec!["quote".into()], asks: false };
        assert_eq!(channels[0].replies, [reply]);
        assert_eq!(channels[0].sends[0].schema, "quote");
    }

    /// Only a WebSocket handshake carries credentials: the `security` of a broker and of its operations is not read.
    #[test]
    fn the_security_of_a_broker_is_not_read() {
        let text = r"
asyncapi: 3.1.0
info: {title: Stock, version: 1.0.0}
servers:
  broker: {host: broker.example.com, protocol: mqtt, security: [{$ref: '#/components/securitySchemes/login'}]}
channels:
  stock: {address: stock, messages: {level: {payload: {type: integer}}}}
operations:
  sendLevel:
    action: send
    channel: {$ref: '#/channels/stock'}
    security: [{$ref: '#/components/securitySchemes/login'}]
components:
  securitySchemes:
    login: {type: userPassword}
";
        let mut diags = Diagnostics::default();
        let (openapi, _, _) = read(&doc(text), &mut diags).unwrap();
        assert!(diags.is_empty(), "{diags:?}");
        assert!(openapi.pointer("/components/securitySchemes").and_then(Value::as_object).is_none_or(Map::is_empty));
    }

    /// The value at a parameter's `location` and a reply's `address` are left out with a warning: the caller fills in
    /// the address, and a reply goes back over the connection of its request.
    #[test]
    fn a_parameter_location_and_a_reply_address_warn() {
        let text = r"
asyncapi: 3.1.0
info: {title: Quotes, version: 1.0.0}
channels:
  ask:
    address: /quotes/{region}
    parameters: {region: {location: '$message.payload#/region'}}
    messages: {quoteRequest: {payload: {type: object}}}
operations:
  receiveQuoteRequest:
    action: receive
    channel: {$ref: '#/channels/ask'}
    reply: {address: {location: '$message.header#/replyTo'}, channel: {$ref: '#/channels/ask'}}
";
        let mut diags = Diagnostics::default();
        read(&doc(text), &mut diags).unwrap();
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(
            warned,
            ["/channels/ask/parameters/region/location", "/operations/receiveQuoteRequest/reply/address"]
        );
    }

    /// Traits merge in order, and the message's own fields win over them (AsyncAPI 3.1 "Traits Merge Mechanism").
    #[test]
    fn traits_merge_under_the_fields_of_their_object() {
        let text = r"
asyncapi: 3.1.0
info: {title: Orders, version: 1.0.0}
channels:
  orders:
    address: /
    messages:
      placed:
        contentType: text/plain
        traits:
          - {contentType: application/json, correlationId: {location: '$message.payload#/first'}}
          - {correlationId: {location: '$message.payload#/second'}}
operations:
  sendPlaced: {action: send, channel: {$ref: '#/channels/orders'}}
";
        let mut diags = Diagnostics::default();
        let (_, channels, _) = read(&doc(text), &mut diags).unwrap();
        let placed = &channels[0].sends[0];
        assert_eq!((placed.kind, placed.correlation.as_deref()), (Kind::Text, Some("/second")));
    }

    /// Operation traits merge as message traits do: in order, under the operation's own fields.
    #[test]
    fn operation_traits_merge_under_the_fields_of_their_operation() {
        let text = r"
asyncapi: 3.1.0
info: {title: Orders, version: 1.0.0}
channels:
  orders:
    address: /
    messages:
      placed: {payload: {type: object}}
operations:
  sendPlaced:
    action: send
    channel: {$ref: '#/channels/orders'}
    traits: [{summary: Sends an order.}, {summary: Sends a placed order.}]
  receivePlaced:
    action: receive
    channel: {$ref: '#/channels/orders'}
    summary: Receives a placed order.
    traits: [{summary: Receives an order.}]
";
        let mut diags = Diagnostics::default();
        let (_, channels, _) = read(&doc(text), &mut diags).unwrap();
        let docs: Vec<Option<&str>> = channels[0].operations.iter().map(|o| o.summary.as_deref()).collect();
        assert_eq!(docs, [Some("Sends a placed order."), Some("Receives a placed order.")]);
    }

    /// A payload in a JSON Schema or `OpenAPI` 3.0 format is a typed schema. One in another format is any JSON value,
    /// with a warning.
    #[test]
    fn schema_formats_read_or_warn() {
        let text = r"
asyncapi: 3.1.0
info: {title: Orders, version: 1.0.0}
channels:
  orders:
    address: /
    messages:
      draft: {payload: {schemaFormat: 'application/schema+yaml;version=draft-07', schema: {type: object}}}
      legacy:
        payload: {schemaFormat: 'application/vnd.oai.openapi;version=3.0.0', schema: {type: string, nullable: true}}
      record: {payload: {schemaFormat: 'application/vnd.apache.avro;version=1.9.0', schema: {type: record}}}
operations:
  sendAll: {action: send, channel: {$ref: '#/channels/orders'}}
";
        let mut diags = Diagnostics::default();
        let (openapi, _, _) = read(&doc(text), &mut diags).unwrap();
        let schemas = openapi.pointer("/components/schemas").unwrap();
        assert_eq!(schemas["draft"], json!({"type": "object"}));
        assert_eq!(schemas["legacy"]["type"], json!(["string", "null"]));
        assert_eq!(schemas["record"], json!({}));
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/channels/orders/messages/record/payload/schemaFormat"]);
    }

    /// An `OpenID Connect` scheme of a WebSocket server becomes the same scheme of the OpenAPI document.
    #[test]
    fn an_openid_connect_scheme_is_read() {
        let text = r"
asyncapi: 3.1.0
info: {title: Stock, version: 1.0.0}
servers:
  live: {host: shop.example.com, protocol: wss, security: [{$ref: '#/components/securitySchemes/staff'}]}
channels:
  stock: {address: /stock, messages: {level: {payload: {type: integer}}}}
operations:
  sendLevel: {action: send, channel: {$ref: '#/channels/stock'}}
components:
  securitySchemes:
    staff: {type: openIdConnect, openIdConnectUrl: 'https://shop.example.com/.well-known/openid-configuration'}
";
        let mut diags = Diagnostics::default();
        let (openapi, _, _) = read(&doc(text), &mut diags).unwrap();
        assert_eq!(
            openapi.pointer("/components/securitySchemes/staff"),
            Some(&json!({
                "type": "openIdConnect",
                "openIdConnectUrl": "https://shop.example.com/.well-known/openid-configuration"
            }))
        );
    }

    /// A draft-07 payload becomes JSON Schema 2020-12 at every depth: `definitions`, tuple `items`, and
    /// `dependencies` of one kind. Its examples stay as written.
    #[test]
    fn a_draft_07_payload_becomes_2020_12() {
        let payload = json!({
            "type": "object",
            "definitions": {"sku": {"type": "string"}},
            "properties": {
                "line": {"items": [{"$ref": "#/definitions/sku"}, {"type": "integer"}], "additionalItems": false},
                "product": {"$ref": "#/components/schemas/Product"},
            },
            "dependencies": {"discount": ["coupon"]},
            "examples": [{"line": {"items": ["A1", 2]}}],
        });
        let mut diags = Diagnostics::default();
        let upgraded = super::schema_2020(&payload, &crate::json::Pointer::root(), &mut diags);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(
            upgraded,
            json!({
                "type": "object",
                "$defs": {"sku": {"type": "string"}},
                "properties": {
                    "line": {"prefixItems": [{"$ref": "#/$defs/sku"}, {"type": "integer"}], "items": false},
                    "product": {"$ref": "#/components/schemas/Product"},
                },
                "dependentRequired": {"discount": ["coupon"]},
                "examples": [{"line": {"items": ["A1", 2]}}],
            })
        );
    }
}
