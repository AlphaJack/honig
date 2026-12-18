//! HTTP: the AsyncAPI channels that `http` and `https` servers carry, as the operations of `OpenAPI` paths.
//!
//! A channel becomes the path of its address. Its operations of one method become one `OpenAPI` operation: the
//! messages the server receives are its request body, the replies to them its responses by the `statusCode` of their
//! `http` binding, and the messages it sends a streamed response, one item per message. The `http` binding of an
//! operation gives its method, `POST` for what the server receives and `GET` for what it sends when it gives none,
//! and its `query`.

use honig::http::StatusCode;
use serde_json::{Map, Value, json};

use crate::asyncapi::Placed;
use crate::asyncapi::read::{Channel, Kind, Message, Operation, Security, Server};
use crate::diag::Diagnostics;
use crate::json::{Fields, Keyword, Member, Pointer, join};

/// Adds the operations of each channel of `channels` on an HTTP server to the `paths` of `openapi`.
pub(crate) fn read(channels: &[Channel], openapi: &mut Value, diags: &mut Diagnostics) -> Vec<Placed> {
    let mut schemas =
        openapi[Member::Components.as_str()][Member::Schemas.as_str()].as_object().cloned().unwrap_or_default();
    let (mut paths, mut placed, mut warned) = (Map::new(), vec![], vec![]);
    for channel in channels.iter().filter(|c| c.servers.iter().any(Server::is_http)) {
        let server = server_security(channel, &mut warned, diags);
        let Some(address) = &channel.address else {
            diags.warning(
                join(&channel.pointer, Member::Address.as_str()),
                format!("channel `{}` has no address: Honig generates nothing for it", channel.key),
            );
            continue;
        };
        let item_at = join(&Pointer::from_escaped("/paths"), address);
        let item = paths.entry(address.clone()).or_insert_with(|| json!({}));
        for (method, ops) in by_method(channel, diags) {
            let at = join(&join(&Pointer::from_escaped("/operations"), &ops[0].key), Member::Bindings.as_str());
            let received: Vec<&Message> = messages(channel, &ops, true);
            let mut parameters = parameters(channel, address, &ops, &mut schemas, &at, diags);
            parameters.extend(headers(&received, &schemas, diags));
            let mut op = json!({ Member::OperationId.as_str(): ops[0].key, Member::Parameters.as_str(): parameters, Member::Responses.as_str(): {} });
            docs(&mut op, &ops);
            if !received.is_empty() {
                op[Member::RequestBody.as_str()] = json!({ Member::Required.as_str(): true, Member::Content.as_str(): content(&received, false, diags) });
            }
            let answers = answers(channel, &received);
            let sent = messages(channel, &ops, false);
            if !answers.is_empty() {
                for op in ops.iter().filter(|o| !o.receives) {
                    diags.warning(
                        join(&Pointer::from_escaped("/operations"), &op.key),
                        format!("a {method} response is the reply to its request: operation `{}` is left out", op.key),
                    );
                }
            }
            op[Member::Responses.as_str()] = match (answers.is_empty(), sent.is_empty()) {
                (true, true) => json!({ "204": { Member::Description.as_str(): "Received." } }),
                (false, _) => responses(&answers, &schemas, diags),
                (true, false) => {
                    let header_sets = sent.iter().flat_map(|m| [&m.headers, &m.http_headers]);
                    for at in header_sets.filter_map(|h| h.as_ref().map(|(at, _)| at)) {
                        diags.warning(at.clone(), "an item of a stream has no headers: these are left out");
                    }
                    json!({ "200": { Member::Description.as_str(): "One item per message.", Member::Content.as_str(): content(&sent, true, diags) } })
                }
            };
            if let Some(security) = security(server, &ops, diags) {
                op[Member::Security.as_str()] = security;
            }
            let source = join(&Pointer::from_escaped("/operations"), &ops[0].key);
            placed.push(Placed {
                at: join(&item_at, &method.to_ascii_lowercase()),
                source,
                requests: received.iter().map(|m| m.pointer.clone()).collect(),
                replies: answers.iter().map(|m| m.pointer.clone()).collect(),
                file: None,
            });
            item[method.to_ascii_lowercase()] = op;
        }
    }
    if !paths.is_empty() {
        openapi[Member::Paths.as_str()] = Value::Object(paths);
        openapi[Member::Components.as_str()][Member::Schemas.as_str()] = Value::Object(schemas);
    }
    placed
}

/// Sets the `summary`, `description` and `externalDocs` of the first of `ops` that has each on `op`, and the tags of
/// all of `ops`.
fn docs(op: &mut Value, ops: &[&Operation]) {
    if let Some(summary) = ops.iter().find_map(|o| o.summary.clone()) {
        op[Member::Summary.as_str()] = Value::String(summary);
    }
    if let Some(description) = ops.iter().find_map(|o| o.description.clone()) {
        op[Member::Description.as_str()] = Value::String(description);
    }
    if let Some(docs) = ops.iter().find_map(|o| o.external_docs.clone()) {
        op[Member::ExternalDocs.as_str()] = docs;
    }
    let mut tags: Vec<&String> = vec![];
    for tag in ops.iter().flat_map(|o| &o.tags) {
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    if !tags.is_empty() {
        op[Member::Tags.as_str()] = json!(tags);
    }
}

/// Returns `channel` of a document that describes the client as the server sees it: what the client sends, the server
/// receives.
pub(super) fn as_server(channel: &Channel) -> Channel {
    let mut channel = channel.clone();
    std::mem::swap(&mut channel.sends, &mut channel.receives);
    for op in &mut channel.operations {
        op.receives = !op.receives;
    }
    for reply in &mut channel.replies {
        reply.asks = !reply.asks;
    }
    channel
}

/// Returns the operations of `channel` by the method of their `http` binding, in document order.
fn by_method<'c>(channel: &'c Channel, diags: &mut Diagnostics) -> Vec<(String, Vec<&'c Operation>)> {
    let mut out: Vec<(String, Vec<&Operation>)> = vec![];
    for op in &channel.operations {
        let given = op.http.as_ref().and_then(|b| b.keyword(Member::Method)).and_then(Value::as_str);
        let method = given.unwrap_or(if op.receives { "POST" } else { "GET" }).to_ascii_uppercase();
        let at = join(
            &join(
                &join(&join(&Pointer::from_escaped("/operations"), &op.key), Member::Bindings.as_str()),
                Member::Http.as_str(),
            ),
            Member::Method.as_str(),
        );
        if !crate::spec::METHODS.contains(&method.to_ascii_lowercase().as_str()) {
            diags.warning(at, format!("`{method}` is no HTTP method: operation `{}` is left out", op.key));
            continue;
        }
        if !op.receives && method != "GET" {
            diags.warning(
                at,
                format!(
                    "a `send` with `{method}` is a request that the application makes, and Honig generates the \
                     server: operation `{}` is left out",
                    op.key
                ),
            );
            continue;
        }
        if !op.receives && op.reply {
            diags.warning(
                join(&join(&Pointer::from_escaped("/operations"), &op.key), Member::Reply.as_str()),
                "over HTTP the server answers requests and sends no request of its own: this `reply` is left out",
            );
        }
        match out.iter_mut().find(|(m, _)| *m == method) {
            Some((_, ops)) => ops.push(op),
            None => out.push((method, vec![op])),
        }
    }
    out
}

/// Returns the messages of `ops` that the application receives, or else sends.
fn messages<'c>(channel: &'c Channel, ops: &[&Operation], receives: bool) -> Vec<&'c Message> {
    let pool = if receives { &channel.receives } else { &channel.sends };
    let names = ops.iter().filter(|o| o.receives == receives).flat_map(|o| &o.messages);
    let mut out: Vec<&Message> = vec![];
    for name in names {
        if let Some(m) = pool.iter().find(|m| m.schema == *name)
            && !out.contains(&m)
        {
            out.push(m);
        }
    }
    out
}

/// Returns the messages that answer one of `received`.
fn answers<'c>(channel: &'c Channel, received: &[&Message]) -> Vec<&'c Message> {
    let names = channel.replies.iter().filter(|r| !r.asks && received.iter().any(|m| m.schema == r.request));
    let mut out: Vec<&Message> = vec![];
    for name in names.flat_map(|r| &r.answers) {
        if let Some(m) = channel.sends.iter().find(|m| m.schema == *name)
            && !out.contains(&m)
        {
            out.push(m);
        }
    }
    out
}

/// Returns the `content` of `messages`: one media type each, their schemas a `oneOf` when several share one. A
/// `stream` sends each message as one item: JSON lines, or the events of `text/event-stream`.
fn content(messages: &[&Message], stream: bool, diags: &mut Diagnostics) -> Value {
    let mut content = Map::new();
    for m in messages {
        let schema = match m.kind {
            Kind::Json => {
                json!({ Keyword::Ref.as_str(): format!("#{}", Pointer::component(Member::Schemas, &m.schema)) })
            }
            Kind::Text => json!({ Keyword::Type.as_str(): "string" }),
            Kind::Binary => json!({ Keyword::Type.as_str(): "string", Keyword::Format.as_str(): "binary" }),
        };
        let essence = m.media.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        let (media, schema) = match (stream, essence.as_str(), m.kind) {
            (true, "text/event-stream", _) => (
                essence.clone(),
                json!({ Keyword::Type.as_str(): "object", Keyword::Properties.as_str(): { "data": schema } }),
            ),
            (true, _, Kind::Json) => ("application/jsonl".to_owned(), schema),
            (true, _, Kind::Text | Kind::Binary) => {
                diags.warning(
                    m.pointer.clone(),
                    "Honig streams JSON lines or the events of `text/event-stream`: this message is left out",
                );
                continue;
            }
            (false, ..) => (essence.clone(), schema),
        };
        let key = if stream { Member::ItemSchema.as_str() } else { Member::Schema.as_str() };
        let entry = content.entry(media).or_insert_with(|| json!({ key: { Keyword::OneOf.as_str(): [] } }));
        if let Some(branches) = entry[key][Keyword::OneOf.as_str()].as_array_mut()
            && !branches.contains(&schema)
        {
            branches.push(schema);
        }
    }
    for entry in content.values_mut() {
        for key in [Member::Schema.as_str(), Member::ItemSchema.as_str()] {
            if let Some([one]) = entry.get(key).and_then(|s| s[Keyword::OneOf.as_str()].as_array()).map(Vec::as_slice) {
                entry[key] = one.clone();
            }
        }
    }
    Value::Object(content)
}

/// Returns a response per status code of `answers`: the `statusCode` of their `http` binding, `200` when it gives none.
fn responses(answers: &[&Message], schemas: &Map<String, Value>, diags: &mut Diagnostics) -> Value {
    let mut responses = Map::new();
    for m in answers {
        let status = m.status.unwrap_or(StatusCode::OK);
        if responses.contains_key(status.as_str()) {
            continue;
        }
        let answers: Vec<&Message> =
            answers.iter().filter(|a| a.status.unwrap_or(StatusCode::OK) == status).copied().collect();
        let headers = headers(&answers, schemas, diags).into_iter().filter_map(|p| {
            let Value::Object(mut p) = p else { return None };
            p.remove(Member::In.as_str());
            let Some(Value::String(name)) = p.remove(Member::Name.as_str()) else { return None };
            Some((name, Value::Object(p)))
        });
        let content = content(&answers, false, diags);
        responses.insert(status.as_str().to_owned(), json!({ Member::Description.as_str(): "The reply.", Member::Content.as_str(): content, Member::Headers.as_str(): Map::from_iter(headers) }));
    }
    Value::Object(responses)
}

/// Returns a header parameter per header of `messages`, required when every message requires it.
fn headers(messages: &[&Message], schemas: &Map<String, Value>, diags: &mut Diagnostics) -> Vec<Value> {
    let each: Vec<Vec<Value>> = messages
        .iter()
        .map(|m| {
            let sets = [&m.headers, &m.http_headers].into_iter().flatten();
            sets.flat_map(|(at, schema)| crate::asyncapi::ws::properties(schema, "header", schemas, at, diags))
                .collect()
        })
        .collect();
    let same = |a: &Value, b: &Value| {
        a[Member::Name.as_str()]
            .as_str()
            .zip(b[Member::Name.as_str()].as_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    let mut out: Vec<Value> = vec![];
    for p in each.iter().flatten() {
        if out.iter().any(|o| same(o, p)) {
            continue;
        }
        let mut p = p.clone();
        let everywhere = each
            .iter()
            .all(|ps| ps.iter().any(|q| same(q, &p) && q.keyword(Member::Required) == Some(&Value::Bool(true))));
        if let Some(p) = p.as_object_mut().filter(|_| !everywhere) {
            p.remove(Member::Required.as_str());
        }
        out.push(p);
    }
    out
}

/// Returns the path parameters of `address` and the query parameters of the `http` binding of each of `ops`.
fn parameters(
    channel: &Channel,
    address: &str,
    ops: &[&Operation],
    schemas: &mut Map<String, Value>,
    at: &Pointer,
    diags: &mut Diagnostics,
) -> Vec<Value> {
    let mut out = crate::asyncapi::ws::path_parameters(channel, address, schemas, diags);
    for query in ops.iter().filter_map(|o| o.http.as_ref()?.keyword(Member::Query)) {
        let at = join(&join(at, Member::Http.as_str()), Member::Query.as_str());
        let upgraded = crate::asyncapi::read::schema_2020(query, &at, diags);
        for p in crate::asyncapi::ws::properties(&upgraded, Member::Query.as_str(), schemas, &at, diags) {
            if !out.iter().any(|o| {
                o.keyword(Member::Name) == p.keyword(Member::Name) && o.keyword(Member::In) == p.keyword(Member::In)
            }) {
                out.push(p);
            }
        }
    }
    out
}

/// Returns the `security` of the first HTTP server of `channel` that lists one. Each other HTTP server of `channel`
/// that lists different `security`, or none, warns once: `warned` keeps the keys of those that did.
fn server_security<'c>(
    channel: &'c Channel,
    warned: &mut Vec<String>,
    diags: &mut Diagnostics,
) -> Option<&'c Security> {
    let http: Vec<&Server> = channel.servers.iter().filter(|s| s.is_http()).collect();
    let first = http.iter().find_map(|s| s.security.as_ref())?;
    for other in http.iter().filter(|s| s.security.as_ref().map(|s| &s.schemes) != Some(&first.schemes)) {
        if warned.contains(&other.key) {
            continue;
        }
        warned.push(other.key.clone());
        let at = other
            .security
            .as_ref()
            .map_or_else(|| join(&Pointer::from_escaped("/servers"), &other.key), |s| s.pointer.clone());
        diags.warning(
            at,
            format!(
                "each request checks the `security` at {} of the first server: this server lists other",
                first.pointer
            ),
        );
    }
    Some(first)
}

/// Returns the `security` of the request of `ops`: that of `server` and the one that every operation of `ops` lists,
/// each alternative of the one with each of the other. Operations of `ops` that list different `security` warn, and
/// the request checks that of the server.
fn security(server: Option<&Security>, ops: &[&Operation], diags: &mut Diagnostics) -> Option<Value> {
    let first = ops.first().and_then(|o| o.security.as_ref());
    let operation = if ops.iter().all(|o| o.security.as_ref().map(|s| &s.schemes) == first.map(|s| &s.schemes)) {
        first
    } else {
        for listed in ops.iter().filter_map(|o| o.security.as_ref()) {
            diags.warning(
                listed.pointer.clone(),
                "the operations of one request list different `security`, and the request checks that of the server: \
                 list the same on each",
            );
        }
        None
    };
    let sides: Vec<&Security> = server.into_iter().chain(operation).collect();
    let alternatives = super::ws::joined(&sides).into_iter().map(|alternative| {
        let schemes = alternative.into_iter().map(|r| (r.scheme, json!(r.scopes)));
        Value::Object(schemes.collect())
    });
    let alternatives: Vec<Value> = alternatives.collect();
    (!alternatives.is_empty()).then_some(Value::Array(alternatives))
}

/// Returns `servers` as `OpenAPI` servers: the `pathname` of each is the path of its URL.
pub(super) fn servers<'s>(servers: impl IntoIterator<Item = &'s Server>) -> Value {
    let servers = servers.into_iter().map(|s| {
        let mut server =
            json!({ Member::Url.as_str(): format!("{}://{}{}", s.protocol, s.host, s.pathname.trim_end_matches('/')) });
        // An `OpenAPI` server variable has a `default`: the first of its `enum` when AsyncAPI gives none.
        let mut variables = s.variables.clone();
        for v in variables.values_mut() {
            if v.keyword(Member::Default).is_none() {
                v[Member::Default.as_str()] =
                    v.pointer("/enum/0").cloned().unwrap_or_else(|| Value::String(String::new()));
            }
        }
        if !variables.is_empty() {
            server[Member::Variables.as_str()] = Value::Object(variables);
        }
        server
    });
    Value::Array(servers.collect())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::diag::Diagnostics;

    fn read(text: &str) -> (Value, Diagnostics) {
        let mut diags = Diagnostics::default();
        let (openapi, _) = crate::asyncapi::read(&crate::parse::parse_str(text).unwrap().0, &mut diags).unwrap();
        (openapi, diags)
    }

    const SHOP: &str = r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, pathname: /v1, protocol: https}
channels:
  orders:
    address: /orders
    messages:
      order: {payload: {type: object}}
      accepted: {payload: {type: object}, bindings: {http: {statusCode: 201}}}
  stock:
    address: /stock/{productId}
    messages:
      level: {payload: {type: integer}, headers: {type: object, properties: {X-Unit: {type: string}}}}
operations:
  placeOrder:
    action: receive
    channel: {$ref: '#/channels/orders'}
    messages: [{$ref: '#/channels/orders/messages/order'}]
    reply: {messages: [{$ref: '#/channels/orders/messages/accepted'}]}
  watchStock: {action: send, channel: {$ref: '#/channels/stock'}}
  changeStock:
    action: receive
    channel: {$ref: '#/channels/stock'}
    bindings: {http: {method: PUT}}
  purgeStock:
    action: receive
    channel: {$ref: '#/channels/stock'}
    bindings: {http: {method: PURGE}}
  askRestock:
    action: send
    channel: {$ref: '#/channels/stock'}
    reply: {messages: [{$ref: '#/channels/stock/messages/level'}]}
  confirmOrder:
    action: send
    channel: {$ref: '#/channels/orders'}
    bindings: {http: {method: POST}}
  quoteOrder:
    action: receive
    channel: {$ref: '#/channels/orders'}
    messages: [{$ref: '#/channels/orders/messages/order'}]
    reply: {messages: [{$ref: '#/channels/orders/messages/accepted'}]}
    bindings: {http: {method: GET}}
  watchOrders: {action: send, channel: {$ref: '#/channels/orders'}}
";

    /// A receive is a `POST` with its message as the body and its reply as the response of the `statusCode` of its
    /// `http` binding, a send a `GET` that streams its messages as JSON lines, and the `http` binding gives another
    /// method. The server's `pathname` is part of the server URL, as the path of an `OpenAPI` server is.
    #[test]
    fn each_operation_becomes_an_operation_of_the_path_of_its_channel() {
        let (openapi, _) = read(SHOP);
        let place = &openapi["paths"]["/orders"]["post"];
        assert_eq!(place["operationId"], "placeOrder");
        assert_eq!(place["requestBody"]["content"]["application/json"]["schema"]["$ref"], "#/components/schemas/order");
        let reply = &place["responses"]["201"]["content"]["application/json"]["schema"];
        assert_eq!(reply["$ref"], "#/components/schemas/accepted");
        assert_eq!(openapi["servers"], json!([{"url": "https://shop.example.com/v1"}]));
        let watch = &openapi["paths"]["/stock/{productId}"]["get"];
        let item = &watch["responses"]["200"]["content"]["application/jsonl"]["itemSchema"];
        assert_eq!(item["$ref"], "#/components/schemas/level");
        assert_eq!(watch["parameters"][0]["name"], "productId");
        let change = &openapi["paths"]["/stock/{productId}"]["put"];
        assert_eq!(change["responses"], json!({"204": {"description": "Received."}}));
    }

    /// A method that HTTP lacks leaves its operation out, and so does a send with a method other than `GET`: the
    /// application makes that request. The headers of a streamed item are left out, the reply to a request that the
    /// application sends is left out, and so is a send of the method of a reply: each warns.
    #[test]
    fn an_unknown_method_and_a_message_binding_warn() {
        let (openapi, diags) = read(SHOP);
        assert!(openapi["paths"]["/stock/{productId}"].get("purge").is_none());
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(
            warned,
            [
                "/operations/confirmOrder/bindings/http/method",
                "/operations/watchOrders",
                "/operations/purgeStock/bindings/http/method",
                "/operations/askRestock/reply",
                "/channels/stock/messages/level/headers"
            ]
        );
    }

    /// The headers of the messages of a request are its header parameters, matched by name in any case. A header is
    /// required when every message of the request requires it.
    #[test]
    fn a_header_is_required_when_every_message_requires_it() {
        let (openapi, diags) = read(
            r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, protocol: https}
channels:
  orders:
    address: /orders
    messages:
      order:
        payload: {type: object}
        headers:
          type: object
          required: [Idempotency-Key, X-Channel]
          properties: {Idempotency-Key: {type: string}, X-Channel: {type: string}}
      quote:
        payload: {type: object}
        headers: {type: object, required: [idempotency-key], properties: {idempotency-key: {type: string}}}
operations:
  placeOrder: {action: receive, channel: {$ref: '#/channels/orders'}}
",
        );
        assert!(diags.is_empty(), "{diags:?}");
        let parameters = &openapi["paths"]["/orders"]["post"]["parameters"];
        assert_eq!(
            *parameters,
            json!([
                {"name": "Idempotency-Key", "in": "header", "schema": {"type": "string"}, "required": true},
                {"name": "X-Channel", "in": "header", "schema": {"type": "string"}}
            ])
        );
    }

    /// The query of a request adds its properties to the parameters of its address. A query property with the name of
    /// an address parameter is another parameter: they differ in where they are.
    #[test]
    fn a_query_property_named_like_an_address_parameter_is_another_parameter() {
        let (openapi, diags) = read(
            r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, protocol: https}
channels:
  stock:
    address: /stock/{productId}
    messages: {level: {payload: {type: integer}}}
operations:
  changeStock:
    action: receive
    channel: {$ref: '#/channels/stock'}
    bindings:
      http:
        method: PUT
        query: {type: object, properties: {locale: {type: string}, productId: {type: string}}}
",
        );
        assert!(diags.is_empty(), "{diags:?}");
        let parameters = openapi["paths"]["/stock/{productId}"]["put"]["parameters"].as_array().unwrap();
        let located: Vec<(&str, &str)> =
            parameters.iter().map(|p| (p["name"].as_str().unwrap(), p["in"].as_str().unwrap())).collect();
        assert_eq!(located, [("productId", "path"), ("locale", "query"), ("productId", "query")]);
    }

    /// The `headers` of the `http` binding of a message are HTTP headers beside its own `headers`, and a `statusCode`
    /// that is no HTTP status code fails.
    #[test]
    fn the_http_binding_of_a_message_gives_headers_and_a_status_code() {
        let (openapi, diags) = read(
            r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, protocol: https}
channels:
  orders:
    address: /orders
    messages:
      order:
        payload: {type: object}
        bindings: {http: {headers: {type: object, properties: {Idempotency-Key: {type: string}}}}}
      placed: {payload: {type: object}, bindings: {http: {statusCode: 700}}}
operations:
  placeOrder:
    action: receive
    channel: {$ref: '#/channels/orders'}
    messages: [{$ref: '#/channels/orders/messages/order'}]
    reply: {messages: [{$ref: '#/channels/orders/messages/placed'}]}
",
        );
        let parameters = &openapi["paths"]["/orders"]["post"]["parameters"];
        assert_eq!(*parameters, json!([{"name": "Idempotency-Key", "in": "header", "schema": {"type": "string"}}]));
        let errors: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(errors, ["/channels/orders/messages/placed/bindings/http/statusCode"]);
        assert!(diags.has_errors());
    }

    /// The `query` of the binding's own example generates: a boolean `additionalProperties` is allowed.
    #[test]
    fn a_query_may_refuse_additional_properties() {
        let (openapi, diags) = read(
            r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, protocol: https}
channels:
  employees: {address: /employees}
operations:
  employees:
    action: send
    channel: {$ref: '#/channels/employees'}
    bindings:
      http:
        method: GET
        query:
          type: object
          required: [companyId]
          properties:
            companyId: {type: number, minimum: 1, description: The Id of the company.}
          additionalProperties: false
        bindingVersion: '0.3.0'
",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let parameters = &openapi["paths"]["/employees"]["get"]["parameters"];
        assert_eq!(parameters[0]["name"], "companyId");
        assert_eq!(parameters[0]["required"], true);
    }

    /// Every request checks the `security` of the first HTTP server that lists one. Each other HTTP server of the
    /// channel that lists different `security`, or none, warns once.
    #[test]
    fn a_server_with_other_security_warns_once() {
        let (openapi, diags) = read(
            r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, protocol: https, security: [{$ref: '#/components/securitySchemes/partner'}]}
  backoffice: {host: backoffice.example.com, protocol: https, security: [{$ref: '#/components/securitySchemes/staff'}]}
  intranet: {host: intranet.example.com, protocol: http}
channels:
  orders: {address: /orders}
  returns: {address: /returns}
operations:
  placeOrder: {action: receive, channel: {$ref: '#/channels/orders'}}
  returnOrder: {action: receive, channel: {$ref: '#/channels/returns'}}
components:
  securitySchemes:
    partner: {type: httpApiKey, name: X-Partner-Key, in: header}
    staff: {type: http, scheme: bearer}
",
        );
        assert_eq!(openapi["paths"]["/orders"]["post"]["security"], json!([{"partner": []}]));
        let warned: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(warned, ["/servers/backoffice/security", "/servers/intranet"]);
    }

    /// An operation keeps its `summary`, `description`, the name of each of its `tags` and its `externalDocs`, their
    /// references followed. The operations of one method share their tags.
    #[test]
    fn an_operation_keeps_its_docs_and_tags() {
        let (openapi, diags) = read(
            r"
asyncapi: 3.1.0
info: {title: Shop, version: 1.0.0}
servers:
  shop: {host: shop.example.com, protocol: https}
channels:
  orders: {address: /orders}
operations:
  placeOrder:
    action: receive
    channel: {$ref: '#/channels/orders'}
    summary: Places an order.
    description: The order ships once paid.
    tags: [{name: orders}, {$ref: '#/components/tags/sales'}]
    externalDocs: {$ref: '#/components/externalDocs/ordering'}
  auditOrder:
    action: receive
    channel: {$ref: '#/channels/orders'}
    tags: [{name: audit}, {name: orders}]
components:
  tags:
    sales: {name: sales}
  externalDocs:
    ordering: {url: 'https://shop.example.com/docs/ordering'}
",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let place = &openapi["paths"]["/orders"]["post"];
        assert_eq!(place["summary"], "Places an order.");
        assert_eq!(place["description"], "The order ships once paid.");
        assert_eq!(place["tags"], json!(["orders", "sales", "audit"]));
        assert_eq!(place["externalDocs"], json!({"url": "https://shop.example.com/docs/ordering"}));
    }
}
