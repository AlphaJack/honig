//! AsyncAPI 1.x and 2.x documents as 3.0 documents, upgraded step by step as the AsyncAPI converter upgrades them: 1.x
//! to 2.0 ([`v1_to_v2`]), then 2.x to 3.0 ([`v2_to_v3`]).
//!
//! The warnings of each step point into the document as written. Every later diagnostic points into the 3.0 document
//! until [`written`] points it back.

mod v1_to_v2;
mod v2_to_v3;

use std::borrow::Cow;

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json::{Fields, Member, Pointer};
use crate::upgrade::{Move, moved, written};

/// Returns `doc` as an AsyncAPI 3.0 or 3.1 document, with the values that each upgrade step moved. `None` when Honig
/// reads no document of its version.
pub(super) fn to_v3<'d>(doc: &'d Value, diags: &mut Diagnostics) -> Option<(Cow<'d, Value>, Vec<Vec<Move>>)> {
    let version = doc.keyword(Member::AsyncApi).and_then(Value::as_str).unwrap_or_default();
    let release = !version.contains('-');
    match version.split('.').next() {
        _ if version.starts_with("3.0.") || version.starts_with("3.1.") => Some((Cow::Borrowed(doc), vec![])),
        Some("2") if release => {
            let (v3, moves) = step(doc.clone(), diags, v2_to_v3::upgrade);
            Some((Cow::Owned(v3), vec![moves]))
        }
        Some("1") if release => {
            let (v2, moves) = step(doc.clone(), diags, v1_to_v2::upgrade);
            let first = diags.0.len();
            let (v3, later) = step(v2, diags, v2_to_v3::upgrade);
            let steps = vec![moves, later];
            for d in &mut diags.0[first..] {
                if let Some(written) = written(&d.pointer, &steps[..1]) {
                    d.pointer = written;
                }
            }
            Some((Cow::Owned(v3), steps))
        }
        _ => {
            diags.error(
                Pointer::from_escaped("/asyncapi"),
                format!("unsupported AsyncAPI version `{version}`: Honig reads the releases 1.x and 2.x, 3.0 and 3.1"),
            );
            None
        }
    }
}

/// Returns `doc` upgraded by `upgrade`, each `$ref` pointing at where its target moved, with each value that moved.
fn step(
    doc: Value,
    diags: &mut Diagnostics,
    upgrade: fn(Value, &mut Diagnostics) -> (Value, Vec<Move>),
) -> (Value, Vec<Move>) {
    let (mut doc, moves) = upgrade(doc, diags);
    rewrite_refs(&mut doc, &moves);
    (doc, moves)
}

/// Points each local `$ref` of `doc` at where `moves` moved its target.
fn rewrite_refs(doc: &mut Value, moves: &[Move]) {
    crate::json::each_object_mut(doc, &Pointer::root(), "", &mut |o, _| {
        if let Some(Value::String(r)) = o.get_mut(Member::Ref.as_str())
            && let Some(target) = r.strip_prefix('#')
            && let Some(to) = moved(&Pointer::from_escaped(target), moves.iter().map(|(from, to)| (from, to)))
        {
            *r = format!("#{to}");
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::to_v3;
    use crate::diag::Diagnostics;

    fn up(text: &str) -> (Value, Vec<String>) {
        let mut diags = Diagnostics::default();
        let doc = to_v3(&crate::parse::parse_str(text).unwrap().0, &mut diags).unwrap().0.into_owned();
        (doc, diags.iter().map(|d| d.pointer.to_string()).collect())
    }

    /// A 2.x `publish` is what the application receives and a `subscribe` what it sends, as the AsyncAPI 2 spec says.
    #[test]
    fn publish_is_received_and_subscribe_is_sent() {
        let (doc, warned) = up(r"
asyncapi: 2.6.0
info: {title: Orders, version: 1.0.0}
channels:
  orders/{region}:
    publish:
      operationId: placeOrder
      message: {messageId: orderPlaced, payload: {type: object}}
    subscribe:
      message:
        oneOf:
          - {$ref: '#/components/messages/Shipped'}
          - {payload: {type: string}}
components:
  messages:
    Shipped: {messageId: orderShipped, payload: {type: object}}
");
        assert!(warned.is_empty(), "{warned:?}");
        let channel = json!({"$ref": "#/channels/orders~1{region}"});
        let at = |m: &str| json!({"$ref": format!("#/channels/orders~1{{region}}/messages/{m}")});
        assert_eq!(
            doc["operations"],
            json!({
                "placeOrder": {"action": "receive", "channel": channel, "messages": [at("orderPlaced")]},
                "orders/{region}.subscribe": {
                    "action": "send", "channel": channel, "messages": [at("orderShipped"), at("subscribe.message.1")]
                },
            })
        );
        let channel = &doc["channels"]["orders/{region}"];
        assert_eq!(channel["address"], "orders/{region}");
        assert_eq!(channel["messages"]["orderPlaced"], json!({"payload": {"type": "object"}}));
        assert_eq!(channel["messages"]["orderShipped"], json!({"$ref": "#/components/messages/Shipped"}));
    }

    /// A server's `url` splits into `host` and `pathname`. A requirement of several schemes together warns, as 3.0 lists
    /// alternatives, and one with OAuth scopes is a copy of its scheme with them.
    #[test]
    fn servers_split_their_url_and_keep_their_security() {
        let (doc, warned) = up(r"
asyncapi: 2.6.0
info: {title: Stock, version: 1.0.0}
servers:
  shop:
    url: wss://shop.example.com/v1
    protocol: wss
    security: [{key: [], staff: [stock:read]}]
channels: {}
components:
  securitySchemes:
    key: {type: httpApiKey, name: key, in: query}
    staff: {type: oauth2, flows: {clientCredentials: {tokenUrl: /token, scopes: {stock:read: Reads stock}}}}
");
        assert_eq!(warned, ["/servers/shop/security/0"]);
        let flows =
            json!({"clientCredentials": {"tokenUrl": "/token", "availableScopes": {"stock:read": "Reads stock"}}});
        assert_eq!(
            doc["servers"]["shop"],
            json!({
                "protocol": "wss", "host": "shop.example.com", "pathname": "/v1",
                "security": [
                    {"$ref": "#/components/securitySchemes/key"},
                    {"type": "oauth2", "flows": flows, "scopes": ["stock:read"]},
                ],
            })
        );
        assert_eq!(doc["components"]["securitySchemes"]["staff"]["flows"], flows);
    }

    /// A parameter takes the `enum`, `default` and `description` of its schema. Any other keyword warns.
    #[test]
    fn a_parameter_takes_what_its_schema_allows() {
        let (doc, warned) = up(r"
asyncapi: 2.0.0
info: {title: Stock, version: 1.0.0}
channels:
  stock/{sku}/{warehouse}:
    parameters:
      sku: {schema: {type: string, description: The product., pattern: '^[A-Z]+$'}, location: $message.payload#/sku}
      warehouse: {description: The warehouse., schema: {const: north, default: north}}
    subscribe: {message: {schemaFormat: application/vnd.aai.asyncapi;version=2.0.0, payload: {type: integer}}}
");
        assert_eq!(warned, ["/channels/stock~1{sku}~1{warehouse}/parameters/sku/schema/pattern"]);
        let channel = &doc["channels"]["stock/{sku}/{warehouse}"];
        assert_eq!(
            channel["parameters"],
            json!({
                "sku": {"location": "$message.payload#/sku", "description": "The product."},
                "warehouse": {"description": "The warehouse.", "enum": ["north"], "default": "north"},
            })
        );
        let payload =
            json!({"schemaFormat": "application/vnd.aai.asyncapi;version=2.0.0", "schema": {"type": "integer"}});
        assert_eq!(channel["messages"]["subscribe.message"]["payload"], payload);
    }

    /// The operations of a channel under `components` are those of `operations` when a channel refers to it.
    #[test]
    fn a_shared_channel_brings_its_operations() {
        let (doc, _) = up(r"
asyncapi: 2.3.0
info: {title: Orders, version: 1.0.0}
channels:
  orders: {$ref: '#/components/channels/orders'}
components:
  channels:
    orders: {subscribe: {operationId: sendOrder, message: {payload: {type: object}}}}
");
        assert_eq!(doc["operations"], json!({"sendOrder": {"$ref": "#/components/operations/sendOrder"}}));
        let op = &doc["components"]["operations"]["sendOrder"];
        assert_eq!((&op["action"], &op["channel"]["$ref"]), (&json!("send"), &json!("#/components/channels/orders")));
    }

    /// A 1.x topic is a channel after `baseTopic`, its dots as slashes. Its list of parameters is a map by template, and
    /// a warning of the 2.x step points into the 1.x document.
    #[test]
    fn a_topic_is_a_channel_and_warnings_point_into_it() {
        let (doc, warned) = up(r"
asyncapi: 1.2.0
info: {title: Stock, version: 1.0.0}
baseTopic: shop
servers: [{url: broker.example.com, scheme: mqtt}]
security: [{key: []}]
topics:
  stock.{sku}:
    parameters: [{schema: {type: integer}}]
    publish: {$ref: '#/components/messages/Level'}
components:
  messages:
    Level: {payload: {type: integer}}
  securitySchemes:
    key: {type: userPassword}
");
        assert_eq!(warned, ["/topics/stock.{sku}/parameters/0/schema/type"]);
        assert_eq!(
            doc["servers"],
            json!({"default": {
                "protocol": "mqtt", "security": [{"$ref": "#/components/securitySchemes/key"}], "host": "broker.example.com"
            }})
        );
        let channel = &doc["channels"]["shop/stock/{sku}"];
        assert_eq!(channel["parameters"], json!({"sku": {}}));
        assert_eq!(channel["messages"]["publish.message"], json!({"$ref": "#/components/messages/Level"}));
        assert_eq!(doc["operations"]["shop/stock/{sku}.publish"]["action"], "receive");
    }

    /// A consumer of a 1.x stream reads what the application sends and writes what it receives.
    #[test]
    fn a_stream_reads_what_the_application_sends() {
        let (doc, _) = up(r"
asyncapi: 1.2.0
info: {title: Stock, version: 1.0.0}
stream:
  framing: {type: chunked}
  read: [{payload: {type: integer}}]
  write: [{payload: {type: string}}]
");
        let actions: Vec<(&str, &Value)> =
            doc["operations"].as_object().unwrap().iter().map(|(k, op)| (k.as_str(), &op["action"])).collect();
        assert_eq!(actions, [("/.publish", &json!("receive")), ("/.subscribe", &json!("send"))]);
        assert_eq!(doc["channels"]["/"]["messages"]["subscribe.message.0"], json!({"payload": {"type": "integer"}}));
        assert!(doc.get("defaultContentType").is_none());
    }

    /// The messages of a 1.x stream of server-sent events are each the data of an event.
    #[test]
    fn an_sse_stream_sends_event_stream_messages() {
        let (doc, _) = up(r"
asyncapi: 1.2.0
info: {title: Stock, version: 1.0.0}
stream:
  framing: {type: sse}
  read: [{payload: {type: integer}}]
");
        assert_eq!(doc["defaultContentType"], "text/event-stream");
    }

    /// A pre-release of 2.0 is no release.
    #[test]
    fn a_pre_release_is_unsupported() {
        let mut diags = Diagnostics::default();
        assert!(to_v3(&json!({"asyncapi": "2.0.0-rc1"}), &mut diags).is_none());
        assert!(diags.has_errors());
    }

    /// A pre-release of 1.x or 2.x is no version that Honig reads.
    #[test]
    fn a_pre_release_is_refused() {
        for version in ["1.2.0-rc1", "2.0.0-rc2"] {
            let mut diags = Diagnostics::default();
            let doc = json!({"asyncapi": version, "info": {"title": "Stock", "version": "1.0.0"}, "channels": {}});
            assert!(to_v3(&doc, &mut diags).is_none(), "{version}");
            let refused: Vec<String> = diags.iter().map(|d| d.pointer.to_string()).collect();
            assert_eq!(refused, ["/asyncapi"], "{version}");
        }
    }

    /// A channel that refers to another keeps its reference, which follows the other to its `x-channelId`. A server
    /// without a `protocol` takes the scheme of its `url`.
    #[test]
    fn a_channel_reference_follows_the_channel_id() {
        let (doc, warned) = up(r"
asyncapi: 2.6.0
info: {title: Stock, version: 1.0.0}
servers:
  shop: {url: 'wss://shop.example.com/live'}
channels:
  stock/levels:
    x-channelId: levels
    subscribe: {message: {payload: {type: integer}}}
  stock/current: {$ref: '#/channels/stock~1levels'}
");
        assert!(warned.is_empty(), "{warned:?}");
        assert_eq!(doc["channels"]["stock/current"], json!({"$ref": "#/channels/levels"}));
        assert_eq!(doc["channels"]["levels"]["address"], "stock/levels");
        assert_eq!(doc["servers"]["shop"]["protocol"], "wss");
    }
}
