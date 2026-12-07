//! The client page of the book on the catalog: the response media type, a conditional request, links, callbacks,
//! event streams and `into_result`. Each runs against a server in memory that answers as the catalog would.

use honig::__private::body_response;
use honig::__private::new_response;
use honig::__private::set_items;
use honig::Bytes;
use honig::Credential;
use honig::ReqwestTransport;
use honig::Sse;
use honig::http::Response;
use honig::http::StatusCode;
use std::sync::Arc;
use std::time::Duration;

use assert_matches::assert_matches;

use super::{Shop, api, honey, ops, types};

/// A client of the catalog whose requests `answer` handles in memory.
fn catalog<F, Fut>(answer: F) -> api::Client
where
    F: Fn(api::Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = api::Response> + Send + 'static,
{
    api::Client::new("", crate::support::loopback(answer)).unwrap().with_bearer("secret")
}

/// The value of header `name` in `req`.
fn header<'r>(req: &'r api::Request, name: &str) -> Option<&'r str> {
    req.headers().get(name)?.to_str().ok()
}

/// A response with `status` and the JSON `body`.
fn json(status: u16, body: &serde_json::Value) -> api::Response {
    body_response(status, "application/json", body.to_string().into_bytes())
}

// ANCHOR: media
/// The catalog as CSV from an operation that answers in JSON unless asked otherwise.
async fn export_as_csv(client: &api::Client) -> Result<ops::export_products::Response, api::ClientError> {
    let params = ops::export_products::Params { media: ops::export_products::Media::Csv };
    client.export_products(params).await
}
// ANCHOR_END: media

#[tokio::test]
async fn the_client_asks_for_the_media_type_it_picks() {
    let client = catalog(|req| {
        assert_eq!(header(&req, "Accept"), Some("text/csv, application/json;q=0.9"));
        std::future::ready(body_response(200, "text/csv", b"id,kind,name\n".to_vec()))
    });
    let csv = ops::export_products::OkBody::Csv("id,kind,name\n".to_owned());
    assert_eq!(export_as_csv(&client).await.unwrap(), ops::export_products::Response::Ok(csv));
}

/// A web shop that owns its client. The type of the client names no transport.
struct WebShop {
    client: api::Client,
}

#[tokio::test]
async fn one_struct_owns_clients_of_different_transports() {
    let in_memory =
        WebShop { client: catalog(|_| std::future::ready(body_response(200, "text/csv", b"id\n".to_vec()))) };
    let client = api::Client::new("http://127.0.0.1:9", ReqwestTransport::new()).unwrap();
    let over_http = WebShop { client: client.with_bearer("secret") };
    let csv = ops::export_products::OkBody::Csv("id\n".to_owned());
    assert_eq!(export_as_csv(&in_memory.client).await.unwrap(), ops::export_products::Response::Ok(csv));
    assert_matches!(export_as_csv(&over_http.client).await, Err(api::ClientError::Transport(_)));
}

// ANCHOR: token-source
/// A token per operation: an export sends the token of the export service, every other call the token of the shop.
async fn per_operation(operation: ops::Operation) -> Result<String, api::ClientError> {
    let token = match operation {
        ops::Operation::ExportProducts => "export-token",
        _ => "shop-token",
    };
    Ok(token.to_owned())
}
// ANCHOR_END: token-source

/// The source gets the operation of each call as `ops::Operation` and picks its token by it.
#[tokio::test]
async fn a_token_source_picks_its_token_by_the_operation() {
    let client = api::Client::new(
        "",
        crate::support::loopback(|req| {
            let sent = header(&req, "Authorization").unwrap_or_default().to_owned();
            std::future::ready(if req.uri().path().ends_with("/export") {
                assert_eq!(sent, "Bearer export-token");
                body_response(200, "text/csv", b"id\n".to_vec())
            } else {
                assert_eq!(sent, "Bearer shop-token");
                json(200, &serde_json::json!([]))
            })
        }),
    )
    .unwrap()
    .with_bearer(Credential::source(per_operation));
    assert!(export_as_csv(&client).await.is_ok());
    assert!(client.list_products(ops::list_products::Params::new()).await.is_ok());
}

// ANCHOR: not-modified
/// The product `id`, or `NotModified` when the copy tagged `etag` is still current.
async fn product_if_changed(
    client: &api::Client,
    id: i64,
    etag: String,
) -> Result<ops::get_product::Response, api::ClientError> {
    client.get_product(ops::get_product::Params::new(id).if_none_match(etag)).await
}
// ANCHOR_END: not-modified

/// A client of the shop itself, which runs in memory.
fn shop() -> api::Client {
    let service = api::Server::new(Shop::default()).into_service();
    api::Client::new("", service).unwrap().with_bearer("secret")
}

/// Adds a product to the shop of `client` and returns it.
async fn added(client: &api::Client) -> types::Product {
    let created = client.create_product(ops::create_product::Params::new(honey())).await.unwrap();
    let ops::create_product::Response::Created(product) = created else { panic!("not created: {created:?}") };
    product
}

/// The shop tags a product with an `ETag`. Honig answers `304` to a request whose `If-None-Match` names it.
#[tokio::test]
async fn a_304_says_the_held_copy_is_current() {
    let client = shop();
    let id = added(&client).await.id();
    let read = client.get_product(ops::get_product::Params::new(id)).await.unwrap();
    let ops::get_product::Response::Ok { etag: Some(etag), .. } = read else { panic!("no ETag: {read:?}") };
    let current = product_if_changed(&client, id, etag).await.unwrap();
    assert_matches!(current, ops::get_product::Response::NotModified { .. });
    let changed = product_if_changed(&client, id, r#""other""#.to_owned()).await.unwrap();
    assert_matches!(changed, ops::get_product::Response::Ok { .. }, "another version");
}

// ANCHOR: params
/// At most `limit` products from `cursor` on. Each call borrows `params`, so the second attempt after a failed
/// connection sends the same value.
async fn page(
    client: &api::Client,
    limit: types::ListProductsLimit,
    cursor: String,
) -> Result<ops::list_products::Response, api::ClientError> {
    let params = ops::list_products::Params::new().limit(limit).cursor(cursor);
    match client.list_products(&params).await {
        Err(api::ClientError::Transport(_)) => client.list_products(&params).await,
        other => other,
    }
}
// ANCHOR_END: params

#[tokio::test]
async fn the_builder_sets_each_parameter_by_its_name() {
    let client = catalog(|req| {
        assert_eq!(req.uri().query(), Some("cursor=5&limit=10"));
        std::future::ready(json(200, &serde_json::json!([])))
    });
    let listed = page(&client, 10.try_into().unwrap(), "5".to_owned()).await.unwrap();
    assert_eq!(listed, ops::list_products::Response::Ok { body: vec![], x_next: None });
}

// ANCHOR: links
/// The `deleteProduct` call that the `DeleteProduct` link of a `getProduct` response fills: the ID of the request.
fn delete_link(request: &ops::get_product::Params) -> ops::delete_product::Params {
    ops::get_product::links::delete_product(request)
}
// ANCHOR_END: links

#[test]
fn the_link_carries_the_id_of_the_request() {
    let request = ops::get_product::Params::new(7);
    assert_eq!(delete_link(&request), ops::delete_product::Params::new(7));
}

// ANCHOR: callback
/// Where the `exportReady` callback goes: the URL in the `notify` parameter of the request.
fn ready_callback(params: &ops::create_export::Params) -> Option<String> {
    ops::create_export::callbacks::export_ready_url(params)
}
// ANCHOR_END: callback

#[test]
fn the_callback_goes_where_the_request_says() {
    let notify = "https://hooks.example.com/a".parse().unwrap();
    let params = ops::create_export::Params::new(notify);
    assert_eq!(ready_callback(&params).as_deref(), Some("https://hooks.example.com/a"));
}

/// The shop answers an export before the file is built, with the ID that `exportReady` carries later.
#[tokio::test]
async fn an_export_answers_202_with_its_id() {
    let client = shop();
    let params = ops::create_export::Params::new("https://hooks.example.com/a".parse().unwrap());
    let first = client.create_export(params.clone()).await.unwrap();
    let second = client.create_export(params).await.unwrap();
    let ops::create_export::Response::Accepted(first) = first;
    let ops::create_export::Response::Accepted(second) = second;
    assert_ne!(first.id, second.id);
}

// ANCHOR: feed
/// The feed after the event that a reconnecting client received last. Each event carries its `id`. The client sends it
/// back as `Last-Event-ID`. `retry` tells clients how long to wait before they reconnect. `None` for an `id` that the
/// feed no longer keeps: answer `409`, so the client reads the catalog again.
fn feed(
    events: &[(String, types::ProductEvent)],
    last_event_id: Option<&str>,
    retry: Duration,
) -> Option<api::Items<types::ProductEvent>> {
    let after = match last_event_id {
        None => 0,
        Some(last) => events.iter().position(|(id, _)| id == last)? + 1,
    };
    let records = events[after..].iter().map(|(id, item)| Sse::with_id(id.clone(), item.clone()));
    Some(api::Items::from_events(records).retry(retry))
}
// ANCHOR_END: feed

/// The shop sends each change to every client of its feed as it happens.
#[tokio::test]
async fn the_shop_sends_each_change_to_its_feed() {
    let client = shop();
    let api::Streamed::Ok(stream) = client.stream_product_events().await.unwrap() else { panic!("no feed") };
    let mut stream = stream.no_reconnect();
    let product = added(&client).await;
    client.delete_product(ops::delete_product::Params::new(product.id())).await.unwrap();
    for event in [types::ProductEventEvent::Created, types::ProductEventEvent::Deleted] {
        let sent = stream.recv().await.expect("an event").unwrap();
        assert_eq!(sent, types::ProductEvent { event, product: product.clone() });
    }
}

/// A client that falls further behind than the feed keeps gets the end of the body, not a silent gap.
#[tokio::test]
async fn a_feed_that_falls_behind_ends() {
    let client = shop();
    let api::Streamed::Ok(stream) = client.stream_product_events().await.unwrap() else { panic!("no feed") };
    let mut stream = stream.no_reconnect();
    for _ in 0..70 {
        added(&client).await;
    }
    let drained = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = stream.recv().await {
            event.unwrap();
        }
    });
    assert!(drained.await.is_ok(), "the feed ends");
}

// ANCHOR: server-url
/// The URL of the first server in the description, with each variable at its default.
fn described_url() -> Option<String> {
    ops::SERVERS.first()?.resolve(&[]).ok()
}
// ANCHOR_END: server-url

#[test]
fn the_description_gives_the_url_of_its_server() {
    assert_eq!(described_url().as_deref(), Some("https://shop.example.com/api/internal/v1"));
}

/// A `200` with the feed of `events` after `last_event_id`, which asks to reconnect after `retry`. A `409` for an
/// `id` that `events` lacks.
fn events_response(
    events: &[(String, types::ProductEvent)],
    last_event_id: Option<&str>,
    retry: Duration,
) -> api::Response {
    let Some(items) = feed(events, last_event_id, retry) else { return new_response(409) };
    let mut resp = new_response(200);
    set_items(&mut resp, "text/event-stream", items, api::Framing::Sse).unwrap();
    resp
}

/// The event that the catalog sends when it adds `name` as the product `id`.
fn created(id: i64, name: &str) -> types::ProductEvent {
    let product = types::Product::Jar(types::Jar::new(id, name.to_owned()));
    types::ProductEvent::new(types::ProductEventEvent::Created, product)
}

// ANCHOR: stream
/// The product events of one connection, decoded as they arrive.
async fn product_events(client: &api::Client) -> Result<Vec<types::ProductEvent>, api::ClientError> {
    let api::Streamed::Ok(stream) = client.stream_product_events().await? else {
        return Ok(vec![]); // the declared `204`: the feed has ended
    };
    let mut stream = stream.no_reconnect();
    let mut events = vec![];
    while let Some(event) = stream.recv().await {
        events.push(event?);
    }
    Ok(events)
}
// ANCHOR_END: stream

#[tokio::test]
async fn the_feed_is_read_to_its_end() {
    let client = catalog(|_| {
        std::future::ready(events_response(&[("e1".to_owned(), created(0, "Acacia honey"))], None, Duration::ZERO))
    });
    assert_eq!(product_events(&client).await.unwrap(), [created(0, "Acacia honey")]);
}

#[tokio::test]
async fn the_feed_sends_its_retry_first_and_each_event_with_its_id() {
    let events = [("e1".to_owned(), created(0, "Acacia honey"))];
    let client = catalog(move |_| std::future::ready(events_response(&events, None, Duration::from_secs(7))));
    let api::Streamed::Ok(mut stream) = client.stream_product_events().await.unwrap() else {
        panic!("no feed");
    };
    assert_eq!(stream.recv().await.unwrap().unwrap(), created(0, "Acacia honey"));
    assert_eq!((stream.retry(), stream.last_event_id()), (Duration::from_secs(7), "e1".to_owned()));
}

// ANCHOR: reconnect
/// How following the feed ended.
#[derive(Debug, PartialEq, Eq)]
enum Followed {
    /// The server answered `204`: the feed has ended.
    Ended,
    /// The server answered `409`: it no longer knows the last event read. Read the catalog again, then follow anew.
    Lost,
}

/// Follows the feed. When the connection ends or breaks off the stream waits for the `retry` of the server. Then it
/// asks again with `Last-Event-ID`. So no event is lost or received twice. It gives up after five failed
/// reconnections in a row.
async fn follow(
    client: &api::Client,
    mut on_event: impl FnMut(types::ProductEvent),
) -> Result<Followed, api::ClientError> {
    let api::Streamed::Ok(stream) = client.stream_product_events().await? else { return Ok(Followed::Ended) };
    let mut stream = stream.max_retries(5);
    while let Some(event) = stream.recv().await {
        match event {
            Ok(event) => on_event(event),
            Err(api::ClientError::ErrorResponse { response, .. })
                if matches!(response.downcast_ref(), Some(ops::stream_product_events::Error::Conflict)) =>
            {
                return Ok(Followed::Lost);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Followed::Ended)
}
// ANCHOR_END: reconnect

#[tokio::test]
async fn the_feed_resumes_after_the_last_event_read() {
    let events = [("e1".to_owned(), created(0, "Acacia honey")), ("e2".to_owned(), created(1, "Chestnut honey"))];
    let asked = Arc::new(std::sync::Mutex::new(vec![]));
    let seen = Arc::clone(&asked);
    // The first connection sends one event and closes. The second sends the next. The third finds the feed ended.
    let client = catalog(move |req| {
        let last = header(&req, "Last-Event-ID").map(str::to_owned);
        seen.lock().unwrap().push(last.clone());
        std::future::ready(match last.as_deref() {
            None => events_response(&events[..1], None, Duration::ZERO),
            Some("e1") => events_response(&events, Some("e1"), Duration::ZERO),
            Some(_) => new_response(204),
        })
    });
    let mut events = vec![];
    assert_eq!(follow(&client, |e| events.push(e)).await.unwrap(), Followed::Ended);
    assert_eq!(events, [created(0, "Acacia honey"), created(1, "Chestnut honey")]);
    assert_eq!(*asked.lock().unwrap(), [None, Some("e1".to_owned()), Some("e2".to_owned())]);
}

/// A reconnection after an event that the feed no longer keeps gets `409`: the client tells it from a resume.
#[tokio::test]
async fn a_feed_that_lost_the_last_event_says_so() {
    let events = [("e1".to_owned(), created(0, "Acacia honey")), ("e2".to_owned(), created(1, "Chestnut honey"))];
    // The first connection sends `e1` and closes. Then the feed keeps only `e2`.
    let client = catalog(move |req| {
        std::future::ready(match header(&req, "Last-Event-ID") {
            None => events_response(&events[..1], None, Duration::ZERO),
            last => events_response(&events[1..], last, Duration::ZERO),
        })
    });
    let mut events = vec![];
    assert_eq!(follow(&client, |e| events.push(e)).await.unwrap(), Followed::Lost);
    assert_eq!(events, [created(0, "Acacia honey")]);
}

// ANCHOR: into-ok
/// Deletes the product `id`. Any answer but the `204` is an `Err`.
async fn delete(client: &api::Client, id: i64) -> Result<(), api::ClientError> {
    Ok(client.delete_product(ops::delete_product::Params::new(id)).await?.into_result()?)
}
// ANCHOR_END: into-ok

/// `into_result` gives the success, or the other answer as the typed `Error` of the operation. `?` turns that into a
/// `ClientError`.
#[tokio::test]
async fn into_result_gives_the_success_and_errs_with_the_rest() -> Result<(), api::ClientError> {
    delete(&catalog(|_| std::future::ready(new_response(204))), 7).await?;
    let missing = catalog(|_| std::future::ready(json(404, &serde_json::json!({"message": "gone"}))));
    let err = delete(&missing, 7).await.unwrap_err();
    assert_eq!(err.to_string(), r#"status 404 (NotFound): {"message":"gone"}"#);
    assert!(matches!(err, api::ClientError::ErrorResponse { status: StatusCode::NOT_FOUND, .. }));
    assert!(!remove(&missing, 7).await?);
    assert!(remove(&catalog(|_| std::future::ready(new_response(204))), 7).await?);
    Ok(())
}

// ANCHOR: into-err
/// Deletes the product `id`. Returns `false` when there was none.
async fn remove(client: &api::Client, id: i64) -> Result<bool, api::ClientError> {
    match client.delete_product(ops::delete_product::Params::new(id)).await?.into_result() {
        Ok(()) => Ok(true),
        Err(ops::delete_product::Error::NotFound(_)) => Ok(false),
    }
}
// ANCHOR_END: into-err

// ANCHOR: codec
/// A synchronous transport sends what `encode_request` returns and hands the answer to `decode_response`. Nothing in
/// between is async.
#[test]
fn a_blocking_transport_encodes_and_decodes_without_the_client() {
    let credentials = api::Credentials::new().with_bearer("secret");
    let params = ops::list_products::Params::new();
    let req = ops::list_products::encode_request("https://shop.example/v1", params, &credentials).unwrap();
    assert_eq!(req.uri(), "https://shop.example/v1/products");
    assert_eq!(req.headers()["authorization"], "Bearer secret");
    let answer = Response::builder()
        .status(200)
        .header("content-type", "application/json")
        .body(Bytes::from_static(b"[]"))
        .unwrap();
    let decoded = ops::list_products::decode_response(answer).unwrap();
    assert_matches!(decoded, ops::list_products::Response::Ok { body, x_next: None } if body.is_empty());
}
// ANCHOR_END: codec

/// A base URL without a scheme fails when the client is built, before any request goes out.
#[test]
fn a_base_url_without_a_scheme_is_refused_when_the_client_is_built() {
    assert!(api::Client::new("localhost:3000", ReqwestTransport::new()).is_err());
}
