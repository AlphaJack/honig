//! | AsyncAPI 2.x | AsyncAPI 3.0 |
//! | --- | --- |
//! | A server's `url` | Its `host` and `pathname`, and its `protocol` when it lists none |
//! | The key of a channel | Its `address`. Its key is its `x-channelId` when it has one |
//! | `publish`: what others publish to the application | An operation with `action: receive` |
//! | `subscribe`: what the application publishes | An operation with `action: send` |
//! | `operationId` | The key of the operation under `operations`, else `<channel>.publish` or `<channel>.subscribe` |
//! | `message` and the members of its `oneOf` | The `messages` of the channel and the references to them of the operation |
//! | A parameter's `schema` | Its `enum`, `default`, `description` and `examples` |
//! | A message's `schemaFormat` and `payload` | A Multi Format Schema `payload` |
//! | A security requirement | A reference to its scheme, or a copy of an `oauth2` or `openIdConnect` scheme with its `scopes` |
//! | The `scopes` of an OAuth flow | Its `availableScopes` |
//! | The root `tags` and `externalDocs` | Those of `info` |
//!
//! A message's key under its channel is its `messageId` or that of the message it refers to. Else it is `message` after
//! the last `.`-separated part of the operation's key, and for a member of `oneOf` its index: `publish.message.0`.
//!
//! What is lost, with a warning:
//!
//! - A keyword of a parameter's schema other than those above, `const` and `type: string`: 3.0 parameters are strings.
//! - That a security requirement lists several schemes together: 3.0 lists alternatives.

use serde_json::{Map, Value, json};

use crate::diag::Diagnostics;
use crate::json::{Fields, Keyword, Member, Pointer, join};
use crate::upgrade::Move;

type Obj = Map<String, Value>;

/// Returns `doc` as a 3.0 document, its `$ref`s not yet rewritten, with each value that moved.
pub(super) fn upgrade(doc: Value, diags: &mut Diagnostics) -> (Value, Vec<Move>) {
    let original = doc.clone();
    let Value::Object(mut doc) = doc else { return (doc, vec![]) };
    let mut cx = Cx { original: &original, moves: vec![], diags };
    doc.insert(Member::AsyncApi.as_str().into(), json!("3.0.0"));
    for key in [Member::Tags, Member::ExternalDocs] {
        let key = key.as_str();
        if doc.keyword(Member::Info).is_some_and(Value::is_object)
            && let Some(v) = doc.remove(key)
            && let Some(Value::Object(info)) = doc.get_mut(Member::Info.as_str())
        {
            info.insert(key.into(), v);
            cx.moves.push((join(&Pointer::root(), key), join(&Pointer::from_escaped("/info"), key)));
        }
    }
    if let Some(Value::Object(servers)) = doc.get_mut(Member::Servers.as_str()) {
        cx.servers(servers, &Pointer::from_escaped("/servers"));
    }
    let mut operations = Obj::new();
    if let Some(Value::Object(channels)) = doc.remove(Member::Channels.as_str()) {
        let channels = cx.channels(channels, &Pointer::from_escaped("/channels"), &mut operations);
        doc.insert(Member::Channels.as_str().into(), Value::Object(channels));
    }
    let mut shared = Obj::new();
    if let Some(Value::Object(components)) = doc.get_mut(Member::Components.as_str()) {
        let at = Pointer::from_escaped("/components");
        if let Some(Value::Object(servers)) = components.get_mut(Member::Servers.as_str()) {
            cx.servers(servers, &join(&at, Member::Servers.as_str()));
        }
        if let Some(Value::Object(channels)) = components.remove(Member::Channels.as_str()) {
            let channels = cx.channels(channels, &join(&at, Member::Channels.as_str()), &mut shared);
            components.insert(Member::Channels.as_str().into(), Value::Object(channels));
        }
        for scheme in object_values(components.get_mut(Member::SecuritySchemes.as_str())) {
            available_scopes(scheme);
        }
        for message in object_values(components.get_mut(Member::Messages.as_str())) {
            multi_format(message);
        }
        if let Some(Value::Object(parameters)) = components.get_mut(Member::Parameters.as_str()) {
            for (name, parameter) in parameters.iter_mut() {
                *parameter = cx.parameter(parameter.take(), &join(&join(&at, Member::Parameters.as_str()), name));
            }
        }
    }
    if !shared.is_empty() {
        let used: Vec<Value> = crate::json::members(&doc, Member::Channels).map(|(_, c)| c.clone()).collect();
        for (key, op) in &shared {
            if used.iter().any(|c| c.keyword(Member::Ref).is_some_and(|r| Some(r) == op.pointer("/channel/$ref"))) {
                operations.insert(
                    key.clone(),
                    json!({Member::Ref.as_str(): format!("#{}", Pointer::component(Member::Operations, key))}),
                );
            }
        }
        if let Some(Value::Object(components)) = doc.get_mut(Member::Components.as_str()) {
            components.insert(Member::Operations.as_str().into(), Value::Object(shared));
        }
    }
    if !operations.is_empty() {
        doc.insert(Member::Operations.as_str().into(), Value::Object(operations));
    }
    (Value::Object(doc), cx.moves)
}

/// Returns the members of the object `v`, none when it is no object.
fn object_values(v: Option<&mut Value>) -> impl Iterator<Item = &mut Value> {
    v.and_then(Value::as_object_mut).into_iter().flat_map(|o| o.values_mut())
}

struct Cx<'a> {
    /// The 2.x document.
    original: &'a Value,
    /// Each value moved so far.
    moves: Vec<Move>,
    diags: &'a mut Diagnostics,
}

impl Cx<'_> {
    /// Splits the `url` of each of `servers`, those at `at`, into its `host` and `pathname`.
    fn servers(&mut self, servers: &mut Obj, at: &Pointer) {
        for (name, server) in servers.iter_mut() {
            if let Value::Object(server) = server
                && !server.has(Member::Ref)
            {
                self.server(server, &join(at, name));
            }
        }
    }

    /// Splits the `url` of `server` at `at` into its `host` and `pathname`.
    fn server(&mut self, server: &mut Obj, at: &Pointer) {
        if let Some(Value::String(url)) = server.remove(Member::Url.as_str()) {
            let (protocol, rest) = url.split_once("://").map_or((None, url.as_str()), |(p, r)| (Some(p), r));
            let (host, pathname) = rest.split_once('/').map_or((rest, None), |(h, p)| (h, Some(format!("/{p}"))));
            server.insert(Member::Host.as_str().into(), json!(host));
            if let Some(pathname) = pathname {
                server.insert(Member::Pathname.as_str().into(), json!(pathname));
            }
            if let Some(protocol) = protocol.filter(|_| !server.has(Member::Protocol)) {
                server.insert(Member::Protocol.as_str().into(), json!(protocol));
            }
        }
        if let Some(list) = server.get_mut(Member::Security.as_str()) {
            *list = self.security(list, &join(at, Member::Security.as_str()));
        }
    }

    /// Returns `channels`, those at `at`, keyed by their ids, with their operations added to `operations`.
    fn channels(&mut self, channels: Obj, at: &Pointer, operations: &mut Obj) -> Obj {
        let mut out = Obj::new();
        for (address, channel) in channels {
            let id = channel.get("x-channelId").and_then(Value::as_str).unwrap_or(&address).to_owned();
            let (old, new) = (join(at, &address), join(at, &id));
            if old != new {
                self.moves.push((old.clone(), new.clone()));
            }
            let channel = match channel {
                Value::Object(channel) if !channel.has(Member::Ref) => {
                    Value::Object(self.channel(channel, &address, &old, &new, operations))
                }
                other @ (Value::Object(_)
                | Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_)) => other,
            };
            out.insert(id, channel);
        }
        out
    }

    /// Returns the 2.x `channel` at `old` as the 3.0 channel at `new`, its operations added to `operations`.
    fn channel(&mut self, mut channel: Obj, address: &str, old: &Pointer, new: &Pointer, operations: &mut Obj) -> Obj {
        channel.insert(Member::Address.as_str().into(), json!(address));
        if let Some(Value::Array(servers)) = channel.get_mut(Member::Servers.as_str()) {
            for s in servers.iter_mut().filter(|s| s.is_string()) {
                let server = join(&join(&Pointer::root(), Member::Servers.as_str()), s.as_str().unwrap_or_default());
                *s = json!({Member::Ref.as_str(): format!("#{server}")});
            }
        }
        if let Some(Value::Object(parameters)) = channel.get_mut(Member::Parameters.as_str()) {
            for (name, parameter) in parameters.iter_mut() {
                *parameter = self.parameter(parameter.take(), &join(&join(old, Member::Parameters.as_str()), name));
            }
        }
        let mut messages = Obj::new();
        for kind in ["publish", "subscribe"] {
            let Some(Value::Object(op)) = channel.get(kind).cloned() else { continue };
            channel.remove(kind);
            let (key, op) = self.operation(op, kind, &join(old, kind), new, &mut messages);
            operations.insert(key, Value::Object(op));
        }
        if !messages.is_empty() {
            channel.insert(Member::Messages.as_str().into(), Value::Object(messages));
        }
        channel
    }

    /// Returns the 2.x operation `op` at `at`, `publish` or `subscribe` after `kind`, with its key. Its messages go to
    /// `messages`, those of its channel at `channel`.
    fn operation(
        &mut self,
        mut op: Obj,
        kind: &str,
        at: &Pointer,
        channel: &Pointer,
        messages: &mut Obj,
    ) -> (String, Obj) {
        let id = channel.last_token();
        let key = match op.remove(Member::OperationId.as_str()) {
            Some(Value::String(key)) => key,
            _ => format!("{id}.{kind}"),
        };
        let base = channel.parent().and_then(|p| p.parent()).unwrap_or_default();
        self.moves.push((at.clone(), join(&join(&base, Member::Operations.as_str()), &key)));
        op.insert(Member::Action.as_str().into(), json!(if kind == "publish" { "receive" } else { "send" }));
        op.insert(Member::Channel.as_str().into(), json!({Member::Ref.as_str(): format!("#{channel}")}));
        if let Some(message) = op.remove(Member::Message.as_str()) {
            let at = join(at, Member::Message.as_str());
            let listed: Vec<(Value, Pointer, Option<usize>)> = match message.keyword(Keyword::OneOf) {
                Some(Value::Array(members)) => members
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (m.clone(), join(&join(&at, Keyword::OneOf.as_str()), &i.to_string()), Some(i)))
                    .collect(),
                _ => vec![(message, at, None)],
            };
            let operation = key.rsplit('.').next().unwrap_or(&key);
            let mut refs = vec![];
            for (mut message, old, index) in listed {
                let message_id = self.message_id(&message).unwrap_or_else(|| match index {
                    Some(i) => format!("{operation}.message.{i}"),
                    None => format!("{operation}.message"),
                });
                let new = join(&join(channel, Member::Messages.as_str()), &message_id);
                self.moves.push((old, new.clone()));
                refs.push(json!({Member::Ref.as_str(): format!("#{new}")}));
                multi_format(&mut message);
                messages.insert(message_id, message);
            }
            op.insert(Member::Messages.as_str().into(), Value::Array(refs));
        }
        if let Some(list) = op.get_mut(Member::Security.as_str()) {
            *list = self.security(list, &join(at, Member::Security.as_str()));
        }
        (key, op)
    }

    /// Returns the `messageId` of `message` or of the message it refers to.
    fn message_id(&self, message: &Value) -> Option<String> {
        referred(self.original, message).keyword(Member::MessageId).and_then(Value::as_str).map(str::to_owned)
    }

    /// Returns the 2.x parameter `parameter` at `at` as a 3.0 parameter.
    fn parameter(&mut self, parameter: Value, at: &Pointer) -> Value {
        let Value::Object(mut parameter) = parameter else { return parameter };
        if let Some(r) = parameter.keyword(Member::Ref) {
            return json!({Member::Ref.as_str(): r});
        }
        let Some(schema) = parameter.remove(Member::Schema.as_str()) else { return Value::Object(parameter) };
        let at = join(at, Member::Schema.as_str());
        let Value::Object(schema) = referred(self.original, &schema) else { return Value::Object(parameter) };
        for (k, v) in schema {
            match Keyword::of(k) {
                Some(Keyword::Enum | Keyword::Default | Keyword::Examples) => {
                    parameter.insert(k.clone(), v.clone());
                }
                Some(Keyword::Const) => {
                    parameter.insert(Keyword::Enum.as_str().into(), json!([v]));
                }
                Some(Keyword::Description) => {
                    parameter.entry(Member::Description.as_str()).or_insert_with(|| v.clone());
                }
                Some(Keyword::Type) if v == "string" => {}
                _ => self.diags.warning(
                    join(&at, k),
                    format!(
                        "an AsyncAPI 3 parameter is a string with `enum`, `default`, `description` and `examples`: \
                         `{k}` is left out"
                    ),
                ),
            }
        }
        Value::Object(parameter)
    }

    /// Returns the 2.x security requirements `list` at `at` as a 3.0 `security` list.
    fn security(&mut self, list: &Value, at: &Pointer) -> Value {
        let schemes = self.original.pointer("/components/securitySchemes");
        let mut out = vec![];
        for (i, requirement) in crate::json::items(Some(list)) {
            let Value::Object(requirement) = requirement else { continue };
            if requirement.len() > 1 {
                self.diags.warning(
                    join(at, &i.to_string()),
                    "AsyncAPI 3 lists security schemes as alternatives: each of these schemes, required together, \
                     lets a client in on its own",
                );
            }
            for (name, scopes) in requirement {
                let scheme = schemes.and_then(|s| s.get(name));
                let kind = scheme.and_then(|s| s.keyword(Member::Type)).and_then(Value::as_str);
                match (scheme, scopes.as_array()) {
                    (Some(scheme), Some(scopes))
                        if !scopes.is_empty() && matches!(kind, Some("oauth2" | "openIdConnect")) =>
                    {
                        let mut scheme = scheme.clone();
                        available_scopes(&mut scheme);
                        if let Some(scheme) = scheme.as_object_mut() {
                            scheme.insert(Member::Scopes.as_str().into(), Value::Array(scopes.clone()));
                        }
                        out.push(scheme);
                    }
                    _ => out.push(
                        json!({Member::Ref.as_str(): format!("#{}", Pointer::component(Member::SecuritySchemes, name))}),
                    ),
                }
            }
        }
        Value::Array(out)
    }
}

/// Returns the value in `doc` that `value` refers to by a local `$ref`, else `value`.
fn referred<'v>(doc: &'v Value, value: &'v Value) -> &'v Value {
    let target = value.keyword(Member::Ref).and_then(Value::as_str).and_then(|r| r.strip_prefix('#'));
    target.and_then(|t| crate::json::pointer(doc, &Pointer::from_escaped(t))).unwrap_or(value)
}

/// Renames the `scopes` of each OAuth flow of `scheme` to `availableScopes`.
fn available_scopes(scheme: &mut Value) {
    for flow in object_values(scheme.get_mut(Member::Flows.as_str())) {
        if let Some(flow) = flow.as_object_mut()
            && let Some(scopes) = flow.remove(Member::Scopes.as_str())
        {
            flow.insert(Member::AvailableScopes.as_str().into(), scopes);
        }
    }
}

/// Moves the `schemaFormat` of `message` into a Multi Format Schema `payload`, and drops its `messageId`.
fn multi_format(message: &mut Value) {
    let Value::Object(message) = message else { return };
    message.remove(Member::MessageId.as_str());
    if let Some(format) = message.remove(Member::SchemaFormat.as_str()) {
        let schema = message.remove(Member::Payload.as_str()).unwrap_or(Value::Null);
        message.insert(
            Member::Payload.as_str().into(),
            json!({Member::SchemaFormat.as_str(): format, Member::Schema.as_str(): schema}),
        );
    }
}
