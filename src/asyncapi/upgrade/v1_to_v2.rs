//! | AsyncAPI 1.x | AsyncAPI 2.0 |
//! | --- | --- |
//! | The list of `servers` | A map: the first server is `default`, the next `server1`, `server2` and so on |
//! | A server's `scheme` and `schemeVersion` | Its `protocol` and `protocolVersion` |
//! | The root `security` | The `security` of each server |
//! | `topics`, each after `baseTopic` and a `.` | `channels`, each key with its dots as slashes |
//! | The message of a topic's `publish` or `subscribe` | The `message` of its `publish` or `subscribe` operation |
//! | A topic's list of `parameters` | A map, each by its `name`, else by the template of the topic at its index |
//! | `stream`: what a consumer `read`s and `write`s | The channel `/`: `read` is `subscribe`, what the application publishes, and `write` is `publish` |
//! | `events`: what the application `receive`s and `send`s | The channel `/`: `receive` is `publish`, `send` is `subscribe` |
//! | A stream `framing` of `type: sse` | `defaultContentType: text/event-stream` |
//!
//! What is lost:
//!
//! - The `delimiter` of a chunked stream: each message is one JSON line.
//! - A topic that is an extension (`x-`).

use serde_json::{Map, Value, json};

use crate::diag::Diagnostics;
use crate::json::{Keyword, Member, Pointer, join};
use crate::upgrade::Move;

type Obj = Map<String, Value>;

/// Returns `doc` as a 2.0 document, its `$ref`s not yet rewritten, with each value that moved.
pub(super) fn upgrade(doc: Value, diags: &mut Diagnostics) -> (Value, Vec<Move>) {
    let Value::Object(mut doc) = doc else { return (doc, vec![]) };
    let mut moves = vec![];
    doc.insert(Member::AsyncApi.as_str().into(), json!("2.0.0"));
    servers(&mut doc, &mut moves);
    let base = doc.remove(Member::BaseTopic.as_str());
    let base = base.as_ref().and_then(Value::as_str).filter(|b| !b.is_empty()).map(|b| format!("{b}."));
    let channels_at = Pointer::from_escaped("/channels");
    let mut channels = Obj::new();
    if let Some(Value::Object(topics)) = doc.remove(Member::Topics.as_str()) {
        for (topic, mut item) in topics.into_iter().filter(|(t, _)| !t.starts_with("x-")) {
            let key = format!("{}{topic}", base.as_deref().unwrap_or_default()).replace('.', "/");
            let (old, new) = (join(&Pointer::from_escaped("/topics"), &topic), join(&channels_at, &key));
            moves.push((old.clone(), new.clone()));
            if let Value::Object(item) = &mut item {
                for kind in ["publish", "subscribe"] {
                    let Some(message) = item.remove(kind) else { continue };
                    let (old, new) = (join(&old, kind), join(&join(&new, kind), Member::Message.as_str()));
                    let message = match message {
                        Value::Array(list) => {
                            diags.warning(
                                old.clone(),
                                "an operation is one message or an object with `oneOf`, not a list: this list is \
                                 read as `oneOf`",
                            );
                            moves.push((old, join(&new, Keyword::OneOf.as_str())));
                            json!({Keyword::OneOf.as_str(): list})
                        }
                        message @ (Value::Null
                        | Value::Bool(_)
                        | Value::Number(_)
                        | Value::String(_)
                        | Value::Object(_)) => {
                            moves.push((old, new));
                            message
                        }
                    };
                    item.insert(kind.into(), json!({Member::Message.as_str(): message}));
                }
                if let Some(Value::Array(list)) = item.remove(Member::Parameters.as_str()) {
                    let parameters = parameters(list, &key, &old, &new, diags, &mut moves);
                    item.insert(Member::Parameters.as_str().into(), Value::Object(parameters));
                }
            }
            channels.insert(key, item);
        }
    } else if let Some(stream) = doc.remove(Member::Stream.as_str()) {
        if stream.pointer("/framing/type") == Some(&json!("sse")) {
            doc.insert(Member::DefaultContentType.as_str().into(), json!("text/event-stream"));
        }
        let sides = [("read", "subscribe"), ("write", "publish")];
        channels.insert("/".into(), lists(&stream, sides, &Pointer::from_escaped("/stream"), &mut moves));
    } else if let Some(events) = doc.remove(Member::Events.as_str()) {
        let sides = [("receive", "publish"), ("send", "subscribe")];
        channels.insert("/".into(), lists(&events, sides, &Pointer::from_escaped("/events"), &mut moves));
    }
    for key in [Member::Stream, Member::Events] {
        doc.remove(key.as_str());
    }
    if !channels.is_empty() {
        doc.insert(Member::Channels.as_str().into(), Value::Object(channels));
    }
    let shared = doc
        .get_mut(Member::Components.as_str())
        .and_then(|c| c.get_mut(Member::Parameters.as_str()))
        .and_then(Value::as_object_mut);
    for parameter in shared.into_iter().flat_map(|p| p.values_mut()) {
        if let Some(parameter) = parameter.as_object_mut() {
            parameter.remove(Member::Name.as_str());
        }
    }
    (Value::Object(doc), moves)
}

/// Turns the list of `servers` of `doc` into a map, each server with the root `security`.
fn servers(doc: &mut Obj, moves: &mut Vec<Move>) {
    let security = doc.remove(Member::Security.as_str());
    let Some(Value::Array(servers)) = doc.remove(Member::Servers.as_str()) else { return };
    let at = Pointer::from_escaped("/servers");
    let mut named = Obj::new();
    for (i, mut server) in servers.into_iter().enumerate() {
        let name = if i == 0 { "default".to_owned() } else { format!("server{i}") };
        if let Value::Object(server) = &mut server {
            for (from, to) in [(Member::Scheme, Member::Protocol), (Member::SchemeVersion, Member::ProtocolVersion)] {
                if let Some(v) = server.remove(from.as_str()) {
                    server.insert(to.as_str().into(), v);
                }
            }
            if let Some(security) = &security {
                server.insert(Member::Security.as_str().into(), security.clone());
            }
        }
        moves.push((join(&at, &i.to_string()), join(&at, &name)));
        named.insert(name, server);
    }
    doc.insert(Member::Servers.as_str().into(), Value::Object(named));
}

/// Returns the channel `/` of the `stream` or `events` object `object` at `at`: each of its lists of messages, by
/// `sides`, is the `oneOf` of the message of an operation.
fn lists(object: &Value, sides: [(&str, &str); 2], at: &Pointer, moves: &mut Vec<Move>) -> Value {
    let channel = Pointer::from_escaped("/channels/~1");
    let mut out = Obj::new();
    for (list, kind) in sides {
        if let Some(messages) = object.get(list) {
            moves.push((
                join(at, list),
                join(&join(&join(&channel, kind), Member::Message.as_str()), Keyword::OneOf.as_str()),
            ));
            out.insert(kind.into(), json!({Member::Message.as_str(): {Keyword::OneOf.as_str(): messages}}));
        }
    }
    Value::Object(out)
}

/// Returns the list of parameters `list` of the topic at `old`, whose channel `key` is at `new`, as a map by name.
fn parameters(
    list: Vec<Value>,
    key: &str,
    old: &Pointer,
    new: &Pointer,
    diags: &mut Diagnostics,
    moves: &mut Vec<Move>,
) -> Obj {
    let templates: Vec<&str> = key.split('{').skip(1).filter_map(|s| s.split_once('}')).map(|(t, _)| t).collect();
    let mut out = Obj::new();
    for (i, mut parameter) in list.into_iter().enumerate() {
        let at = join(&join(old, Member::Parameters.as_str()), &i.to_string());
        let name = match parameter.as_object_mut().and_then(|p| p.remove(Member::Name.as_str())) {
            Some(Value::String(name)) => Some(name),
            _ => templates.get(i).map(|t| (*t).to_owned()),
        };
        let Some(name) = name else {
            diags.warning(at, "this parameter has no `name` and its topic no template at its index: it is left out");
            continue;
        };
        moves.push((at, join(&join(new, Member::Parameters.as_str()), &name)));
        out.insert(name, parameter);
    }
    out
}
