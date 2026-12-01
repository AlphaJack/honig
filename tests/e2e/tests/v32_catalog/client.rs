//! The client page of the book on the catalog: the response media type, a conditional request, links, callbacks,
//! event streams and `into_result`. Each runs against a server in memory that answers as the catalog would.

use honig::http::HeaderValue;
use std::time::Duration;

use assert_matches::assert_matches;

use super::{api, honey, ops, types};

/// A client of the catalog whose requests `answer` handles in memory.
fn catalog<F, Fut>(answer: F) -> api::Client<impl api::Transport>
where
    F: Fn(api::Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = api::Response> + Send + 'static,
{
    api::Client::new(crate::support::loopback(answer)).with_api_key("secret")
}

/// The value of header `name` in `req`.
fn header<'r>(req: &'r api::Request, name: &str) -> Option<&'r str> {
    req.headers().get(name)?.to_str().ok()
}

/// A response with `status` and the JSON `body`.
fn json(status: u16, body: &serde_json::Value) -> api::Response {
    honig::__private::body_response(status, "application/json", body.to_string().into_bytes())
}

// ANCHOR: media
/// The catalog as CSV from an operation that answers in JSON unless asked otherwise.
async fn export_as_csv(
    client: &api::Client<impl api::Transport>,
) -> Result<ops::export_products::Response, api::ClientError> {
    let params = ops::export_products::Params { media: ops::export_products::Media::Csv };
    client.export_products(params).await
}
// ANCHOR_END: media

#[tokio::test]
async fn the_client_asks_for_the_media_type_it_picks() {
    let client = catalog(|req| {
        assert_eq!(header(&req, "Accept"), Some("text/csv, application/json;q=0.9"));
        std::future::ready(honig::__private::body_response(200, "text/csv", b"id,kind,name\n".to_vec()))
    });
    let csv = ops::export_products::OkBody::Csv("id,kind,name\n".to_owned());
    assert_eq!(export_as_csv(&client).await.unwrap(), ops::export_products::Response::Ok(csv));
}

// ANCHOR: not-modified
/// The product `id` or `None` when the copy tagged `etag` is still current.
async fn product_if_changed(
    client: &api::Client<impl api::Transport>,
    id: i64,
    etag: &str,
) -> Result<Option<ops::get_product::Response>, api::ClientError> {
    let params = ops::get_product::Params { if_none_match: Some(etag.to_owned()), ..ops::get_product::Params::new(id) };
    Ok(match client.get_product(params).await? {
        ops::get_product::Response::NotModified => None,
        other => Some(other),
    })
}
// ANCHOR_END: not-modified

#[tokio::test]
async fn a_304_says_the_held_copy_is_current() {
    let client = catalog(|req| {
        assert_eq!(header(&req, "If-None-Match"), Some(r#""v1""#));
        let mut not_modified = honig::__private::new_response(304);
        not_modified.headers_mut().append("etag", HeaderValue::from_static(r#""v1""#));
        std::future::ready(not_modified)
    });
    assert_eq!(product_if_changed(&client, 7, r#""v1""#).await.unwrap(), None);
}

// ANCHOR: params
/// At most ten products with `tag`. The builder sets each parameter by its name. Each call borrows `params`, so
/// the second attempt after a failed connection sends the same value.
async fn tagged(
    client: &api::Client<impl api::Transport>,
    tag: &str,
) -> Result<ops::list_products::Response, Box<dyn std::error::Error + Send + Sync>> {
    let params = ops::list_products::Params::builder().limit(10).tags(vec![tag.to_owned()]).build()?;
    match client.list_products(&params).await {
        Err(api::ClientError::Transport(_)) => Ok(client.list_products(&params).await?),
        other => Ok(other?),
    }
}
// ANCHOR_END: params

#[tokio::test]
async fn the_builder_sets_each_parameter_by_its_name() {
    let client = catalog(|req| {
        assert_eq!(req.uri().query(), Some("limit=10&tags=acacia"));
        std::future::ready(json(200, &serde_json::json!([])))
    });
    let listed = tagged(&client, "acacia").await.unwrap();
    assert_eq!(listed, ops::list_products::Response::Ok { body: vec![], x_next: None });
}

// ANCHOR: links
/// The `deleteProduct` call that the `DeleteProduct` link of a `getProduct` response fills: the ID of the request.
fn delete_link(request: &ops::get_product::Params, body: &serde_json::Value) -> Option<ops::delete_product::Params> {
    let link = ops::get_product::links::DeleteProduct::new(request, body);
    Some(ops::delete_product::Params::new(link.product_id?))
}
// ANCHOR_END: links

#[test]
fn the_link_carries_the_id_of_the_request() {
    let request = ops::get_product::Params::new(7);
    let body = serde_json::json!({"kind": "jar", "name": "Acacia honey"});
    assert_eq!(delete_link(&request, &body), Some(ops::delete_product::Params::new(7)));
}

// ANCHOR: callback
/// Where the `productCreated` callback goes: the URL in the `notify` parameter of the request.
fn created_callback(params: &ops::create_product::Params) -> Option<String> {
    ops::create_product::callbacks::product_created_url(params, &api::Exchange::default())
}
// ANCHOR_END: callback

#[test]
fn the_callback_goes_where_the_request_says() {
    let notify = "https://hooks.example.com/a".parse().ok();
    let params = ops::create_product::Params { notify, ..ops::create_product::Params::new(honey()) };
    assert_eq!(created_callback(&params).as_deref(), Some("https://hooks.example.com/a"));
}

// ANCHOR: feed
/// The feed after the event that a reconnecting client received last. Each event carries its `id`. The client sends it
/// back as `Last-Event-ID`. `retry` tells clients how long to wait before they reconnect. On a quiet minute a
/// comment goes out. So proxies keep the connection open.
fn feed(
    events: &[(String, types::ProductEvent)],
    last_event_id: Option<&str>,
    retry: Duration,
) -> api::Items<types::ProductEvent> {
    let after = events.iter().position(|(id, _)| Some(id.as_str()) == last_event_id).map_or(0, |i| i + 1);
    let records = events[after..].iter().map(|(id, item)| honig::Sse::with_id(id.clone(), item.clone()));
    api::Items::from_events(records).retry(retry).heartbeat(Duration::from_secs(60))
}
// ANCHOR_END: feed

// ANCHOR: live-feed
/// The feed of a running shop. `changes` is the channel that the shop sends each change to. Every request subscribes
/// and gets the changes from then on. The stream ends when the shop drops the sender.
fn live_feed(changes: &tokio::sync::broadcast::Sender<types::ProductEvent>) -> api::Items<types::ProductEvent> {
    use tokio::sync::broadcast::error::RecvError;
    let events = futures_util::stream::unfold(changes.subscribe(), |mut changes| async move {
        loop {
            match changes.recv().await {
                Ok(event) => return Some((event, changes)),
                // This subscriber was too slow and missed events. It goes on with the next one.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return None,
            }
        }
    });
    api::Items::stream(events)
}
// ANCHOR_END: live-feed

#[tokio::test]
async fn the_live_feed_sends_each_change_as_it_happens() {
    let (changes, _) = tokio::sync::broadcast::channel(8);
    let items = live_feed(&changes);
    changes.send(created(0, "Acacia honey")).unwrap();
    drop(changes);
    let mut resp = honig::__private::new_response(200);
    honig::__private::set_items(&mut resp, "text/event-stream", items, api::Framing::Sse).unwrap();
    let resp = std::sync::Mutex::new(Some(resp));
    let client = catalog(move |_| {
        std::future::ready(resp.lock().unwrap().take().unwrap_or_else(|| honig::__private::new_response(204)))
    });
    assert_eq!(product_events(&client).await.unwrap(), [created(0, "Acacia honey")]);
}

// ANCHOR: server-url
/// The URL of the first server in the description, with each variable at its default.
fn described_url() -> Option<String> {
    api::client::SERVERS.first()?.resolve(&[]).ok()
}
// ANCHOR_END: server-url

#[test]
fn the_description_gives_the_url_of_its_server() {
    assert_eq!(described_url().as_deref(), Some("https://shop.example.com/v1"));
}

/// A `200` with the feed of `events` after `last_event_id`, which asks to reconnect after `retry`.
fn events_response(
    events: &[(String, types::ProductEvent)],
    last_event_id: Option<&str>,
    retry: Duration,
) -> api::Response {
    let mut resp = honig::__private::new_response(200);
    let items = feed(events, last_event_id, retry);
    honig::__private::set_items(&mut resp, "text/event-stream", items, api::Framing::Sse).unwrap();
    resp
}

/// The event that the catalog sends when it adds `name` as the product `id`.
fn created(id: i64, name: &str) -> types::ProductEvent {
    let product = types::Product::Jar(types::Jar::new(id, name.to_owned()));
    types::ProductEvent::new(types::ProductEventEvent::Created, product)
}

// ANCHOR: stream
/// The product events of one connection, decoded as they arrive.
async fn product_events(
    client: &api::Client<impl api::Transport>,
) -> Result<Vec<types::ProductEvent>, api::ClientError> {
    let params = ops::stream_product_events::Params::new();
    let api::Streamed::Ok(stream) = client.stream_product_events(params).await? else {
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
    let params = ops::stream_product_events::Params::new();
    let api::Streamed::Ok(mut stream) = client.stream_product_events(params).await.unwrap() else {
        panic!("no feed");
    };
    assert_eq!(stream.recv().await.unwrap().unwrap(), created(0, "Acacia honey"));
    assert_eq!((stream.retry(), stream.last_event_id()), (Duration::from_secs(7), "e1".to_owned()));
}

// ANCHOR: reconnect
/// Follows the feed. When the connection ends or breaks off the stream waits for the `retry` of the server. Then it
/// asks again with `Last-Event-ID`. So no event is lost or received twice. It ends when the server answers `204` or
/// after five failed reconnections in a row.
async fn follow(
    client: &api::Client<impl api::Transport>,
    mut on_event: impl FnMut(types::ProductEvent),
) -> Result<(), api::ClientError> {
    let params = ops::stream_product_events::Params::new();
    let api::Streamed::Ok(stream) = client.stream_product_events(params).await? else {
        return Ok(()); // the declared `204`: the feed has ended
    };
    let mut stream = stream.max_retries(5);
    while let Some(event) = stream.recv().await {
        on_event(event?);
    }
    Ok(())
}
// ANCHOR_END: reconnect

#[tokio::test]
async fn the_feed_resumes_after_the_last_event_read() {
    let events = [("e1".to_owned(), created(0, "Acacia honey")), ("e2".to_owned(), created(1, "Chestnut honey"))];
    let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let seen = std::sync::Arc::clone(&asked);
    // The first connection sends one event and closes. The second sends the next. The third finds the feed ended.
    let client = catalog(move |req| {
        let last = header(&req, "Last-Event-ID").map(str::to_owned);
        seen.lock().unwrap().push(last.clone());
        std::future::ready(match last.as_deref() {
            None => events_response(&events[..1], None, Duration::ZERO),
            Some("e1") => events_response(&events, Some("e1"), Duration::ZERO),
            Some(_) => honig::__private::new_response(204),
        })
    });
    let mut events = vec![];
    follow(&client, |e| events.push(e)).await.unwrap();
    assert_eq!(events, [created(0, "Acacia honey"), created(1, "Chestnut honey")]);
    assert_eq!(*asked.lock().unwrap(), [None, Some("e1".to_owned()), Some("e2".to_owned())]);
}

// ANCHOR: into-ok
/// Deletes the product `id`. Any answer but the `204` is an `Err`.
async fn delete(
    client: &api::Client<impl api::Transport>,
    id: i64,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    client.delete_product(ops::delete_product::Params::new(id)).await?.into_result()?;
    Ok(())
}
// ANCHOR_END: into-ok

/// `into_result` gives the success and any other response as an `Err` that `?` turns into any error type.
#[tokio::test]
async fn into_result_gives_the_success_and_errs_with_the_rest() -> Result<(), Box<dyn std::error::Error + Send + Sync>>
{
    delete(&catalog(|_| std::future::ready(honig::__private::new_response(204))), 7).await?;
    let missing = catalog(|_| std::future::ready(json(404, &serde_json::json!({"message": "gone"}))));
    let err = missing.delete_product(ops::delete_product::Params::new(7)).await?.into_result().unwrap_err();
    assert_matches!(*err, ops::delete_product::Response::NotFound(_));
    assert_eq!(err.to_string(), "status 404 (NotFound)");
    Ok(())
}
