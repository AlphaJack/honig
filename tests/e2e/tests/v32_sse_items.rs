//! A non-array `schema` on SSE or JSON Lines types each item. SSE comment
//! blocks (heartbeats) carry no item.

use crate::support;

use e2e::v32_sse_items::api::{self, operations as ops, types};
use futures_util::StreamExt;
use honig::__private::new_response;
use honig::__private::sse_decode;
use honig::Body;
use honig::ByteStream;
use honig::Bytes;
use honig::ReqwestTransport;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use honig::http::header;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::Notify;

/// Bytes in the pieces a server flushes them in.
fn pieces(pieces: Vec<&'static [u8]>) -> ByteStream {
    let pieces = pieces.into_iter().map(|p| Ok(Bytes::from_static(p)));
    ByteStream::chunks(futures_util::stream::iter(pieces), None)
}

fn hive(hive: &str, jars: i64) -> types::HiveEvent {
    types::HiveEvent::new(hive, jars)
}

#[test]
fn a_non_array_schema_types_each_item() {
    // Compiles only when the bodies are `Items<HiveEvent>` and not `Items<Value>`.
    let _ = ops::hive_stream::Response::Ok(api::Items::from(vec![hive("a", 1)]));
    let _ = ops::hive_lines::Response::Ok(api::Items::from(vec![hive("a", 1)]));
}

#[tokio::test]
async fn heartbeats_are_skipped_while_streaming() {
    let chunks: Vec<&'static [u8]> = vec![
        b":heartbeat\n\n",
        b"data: {\"hive\":\"a\",\"jars\":1}\n\n: keep-alive\n",
        b"\n",
        b"data: {\"hive\":\"b\",\"jars\":2}\n\n:heartbeat\n\n",
    ];
    let mut stream = api::ItemStream::<types::HiveEvent>::new(Some(200), pieces(chunks), api::Framing::Sse);
    let mut got = vec![];
    while let Some(item) = stream.next().await {
        got.push(item.expect("every block left is an event"));
    }
    assert_eq!(got, vec![hive("a", 1), hive("b", 2)]);
}

#[test]
fn heartbeats_are_skipped_in_a_buffered_body() {
    let body = b":heartbeat\n\ndata: {\"hive\":\"a\",\"jars\":1}\n\n:heartbeat\n\n";
    let got: Vec<types::HiveEvent> = sse_decode(Some(200), body).expect("decodes");
    assert_eq!(got, vec![hive("a", 1)]);
}

/// Answers the hive operations; the others are not reached.
#[derive(Default)]
struct Hives {
    /// Lets the second hive of a stream go.
    release: Arc<Notify>,
}

impl Hives {
    /// Sends one reading of hive `name` at once and keeps the stream open until `release` lets the second go.
    fn one_then_held(&self, name: String) -> api::Items<types::HiveEvent> {
        let release = Arc::clone(&self.release);
        let first = hive(&name, 1);
        let held = futures_util::stream::once(async move {
            release.notified().await;
            hive(&name, 2)
        });
        api::Items::stream(futures_util::stream::once(async { first }).chain(held))
    }
}

impl api::Api for Hives {
    async fn hive_stream(&self, req: ops::hive_stream::Request) -> Result<ops::hive_stream::Response, api::ApiError> {
        Ok(ops::hive_stream::Response::Ok(self.one_then_held(req.params.hive)))
    }
    async fn hive_changes(
        &self,
        req: ops::hive_changes::Request,
    ) -> Result<ops::hive_changes::Response, api::ApiError> {
        let name = req.params.hive;
        let changes = vec![hive(&name, 3).into(), types::HiveClosed::new(name, true).into()];
        Ok(ops::hive_changes::Response::Ok(api::Items::from(changes)))
    }
    async fn hive_lines(&self, req: ops::hive_lines::Request) -> Result<ops::hive_lines::Response, api::ApiError> {
        Ok(ops::hive_lines::Response::Ok(self.one_then_held(req.params.hive)))
    }
    async fn hive_updates(
        &self,
        req: ops::hive_updates::Request,
    ) -> Result<ops::hive_updates::Response, api::ApiError> {
        let hive = req.params.hive;
        let data = std::collections::BTreeMap::from([("hive".to_owned(), serde_json::Value::from(hive.as_str()))]);
        let update = types::builders::HiveUpdatesOkItem {}.id(hive).data(data).build();
        Ok(ops::hive_updates::Response::Ok(api::Items::from(vec![update])))
    }
    async fn support_stream(
        &self,
        req: ops::support_stream::Request,
    ) -> Result<ops::support_stream::Response, api::ApiError> {
        let event = [("ticket".to_owned(), serde_json::Value::from(req.params.ticket))].into();
        Ok(ops::support_stream::Response::Ok(api::Items::from(vec![event])))
    }
    /// Decodes the hive readings of a JSON Lines body one at a time. An item that does not parse, or one past a limit
    /// of the sequence, is an `Err`, and `?` refuses the request.
    async fn hive_batch(&self, mut req: ops::hive_batch::Request) -> Result<ops::hive_batch::Response, api::ApiError> {
        use futures_util::StreamExt as _;
        let mut jars = 0;
        while let Some(hive) = req.params.body.next().await {
            jars += hive?.jars;
        }
        tracing::debug!(jars, "hives received");
        Ok(ops::hive_batch::Response::NoContent)
    }
    async fn hive_top(&self, req: ops::hive_top::Request) -> Result<ops::hive_top::Response, api::ApiError> {
        // As many hives as asked, even where the description allows two: the server sends what its code produces.
        let top = (1..=req.params.limit.get()).map(|jars| hive(&format!("h{jars}"), jars));
        Ok(ops::hive_top::Response::Ok(api::Items::from(top.collect::<Vec<_>>())))
    }
}

/// `minItems`, `maxItems` and `uniqueItems` of a sequence apply on both sides: the server refuses a request body past
/// them, and a client decoding a response as it arrives gets an `Err` at the item past `maxItems`.
#[tokio::test]
async fn a_sequence_is_held_to_its_item_limits_on_both_sides() {
    let service = api::Server::new(Hives::default()).into_service();
    let client = api::Client::new("", service).unwrap();
    let batch = async |hives: Vec<types::HiveEvent>| client.hive_batch(api::Items::from(hives)).await;
    assert!(matches!(batch(vec![hive("a", 1), hive("b", 2)]).await, Ok(ops::hive_batch::Response::NoContent)));
    for (hives, why) in [
        (vec![hive("a", 1)], "at least 2 items required"),
        (vec![hive("a", 1), hive("b", 2), hive("c", 3), hive("d", 4)], "at most 3 items allowed"),
        (vec![hive("a", 1), hive("a", 1)], "items must be unique"),
    ] {
        let refused = batch(hives).await.expect_err(why).to_string();
        assert!(refused.contains("400") && refused.contains(why), "{refused}");
    }
    let read = (async {
        let three = ops::hive_top::builders::Params { limit: 3 }.build().unwrap();
        let Ok(api::Streamed::Stream(mut items)) = client.hive_top(three).await else { panic!("the stream") };
        let mut read = vec![];
        while let Some(item) = items.next().await {
            read.push(item.map_err(|e| e.to_string()));
        }
        read
    })
    .await;
    assert_eq!(read.len(), 3, "{read:?}");
    assert_eq!(read[1], Ok(hive("h2", 2)));
    assert!(read[2].as_ref().is_err_and(|e| e.contains("at most 2 items allowed")), "{read:?}");
}

/// A feed that ends with `data: [DONE]`: the end marker is no event, so it is a decode error whose body a client
/// checks to stop.
#[tokio::test]
async fn a_done_marker_ends_the_feed() {
    let chunks: Vec<&'static [u8]> = vec![b"data: {\"hive\":\"a\",\"jars\":1}\n\n", b"data: [DONE]\n\n"];
    let mut stream = api::ItemStream::<types::HiveEvent>::new(Some(200), pieces(chunks), api::Framing::Sse);
    let mut events = vec![];
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(api::ClientError::Decode { body, .. }) if body.ends_with(b"[DONE]") => break,
            Err(error) => panic!("{error}"),
        }
    }
    assert_eq!(events, [hive("a", 1)]);
}

/// A declared error that answers a reconnection ends the stream with the operation's typed `Error`, not a bare status.
#[tokio::test]
async fn a_declared_error_on_a_reconnection_is_typed() {
    let calls = Arc::new(AtomicUsize::new(0));
    let transport = support::loopback(move |_: honig::Request| {
        let (status, media, body): (StatusCode, &str, &[u8]) = if calls.fetch_add(1, Ordering::Relaxed) == 0 {
            (StatusCode::OK, "text/event-stream", b"id: e1\nretry: 1\ndata: {\"hive\":\"a\",\"jars\":1}\n\n")
        } else {
            (StatusCode::CONFLICT, "text/plain", b"")
        };
        let mut resp = new_response(status);
        resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(media));
        *resp.body_mut() = Body::from(body.to_vec());
        std::future::ready(resp)
    });
    let client = api::Client::new("", transport).unwrap();
    let Ok(api::Streamed::Stream(mut items)) = client.hive_stream("a".to_owned()).await else { panic!("the stream") };
    assert_eq!(items.next().await.map(Result::unwrap), Some(hive("a", 1)));
    let Some(Err(api::ClientError::ErrorResponse { status, response })) = items.next().await else {
        panic!("the 409 of the reconnection")
    };
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(matches!(
        response.downcast_ref::<ops::hive_stream::ErrorResponse>(),
        Some(ops::hive_stream::ErrorResponse::Conflict)
    ));
    assert!(items.next().await.is_none(), "a declared error ends the stream");
}

/// Each event reaches the client over HTTP while its stream stays open, as SSE and as JSON Lines: nothing holds it
/// back until the next event or the end.
#[tokio::test]
async fn each_event_arrives_while_its_stream_stays_open() {
    let hives = Hives::default();
    let release = Arc::clone(&hives.release);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let router = axum::Router::new().fallback_service(api::Server::new(hives).into_service());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let client = api::Client::new(base_url, ReqwestTransport::new()).unwrap();
    let Ok(Ok(api::Streamed::Stream(sse))) = tokio::time::timeout(HELD, client.hive_stream("a".to_owned())).await
    else {
        panic!("the head of the SSE stream, while the second hive is held")
    };
    first_while_held(sse, &release).await;
    let Ok(Ok(api::Streamed::Stream(lines))) = tokio::time::timeout(HELD, client.hive_lines("a".to_owned())).await
    else {
        panic!("the head of the JSON Lines stream, while the second hive is held")
    };
    first_while_held(lines, &release).await;
}

/// The hive and the ticket of a request reach the events that answer it.
#[tokio::test]
async fn an_event_answers_from_its_request() {
    let client = api::Client::new("", api::Server::new(Hives::default()).into_service()).unwrap();
    let Ok(api::Streamed::Stream(updates)) = client.hive_updates("north".to_owned()).await else {
        panic!("the updates")
    };
    let updates: Vec<_> = updates.no_reconnect().map(Result::unwrap).collect().await;
    let data = std::collections::BTreeMap::from([("hive".to_owned(), serde_json::json!("north"))]);
    assert_eq!(updates, [types::builders::HiveUpdatesOkItem {}.id("north").data(data).build()]);
    let Ok(api::Streamed::Stream(events)) = client.support_stream(7).await else { panic!("the support events") };
    let events: Vec<_> = events.no_reconnect().map(Result::unwrap).collect().await;
    assert_eq!(events, [[("ticket".to_owned(), serde_json::json!(7))].into()]);
}

/// Each event of a stream of a union decodes as the branch its data fits.
#[tokio::test]
async fn each_event_of_a_union_decodes_as_its_branch() {
    let client = api::Client::new("", api::Server::new(Hives::default()).into_service()).unwrap();
    let Ok(api::Streamed::Stream(changes)) = client.hive_changes("north".to_owned()).await else {
        panic!("the changes")
    };
    let changes: Vec<_> = changes.no_reconnect().map(Result::unwrap).collect().await;
    assert_eq!(changes, [hive("north", 3).into(), types::HiveClosed::new("north", true).into()]);
}

/// How long a test waits for what must arrive while the server holds the next hive.
const HELD: Duration = Duration::from_secs(2);

/// Reads the first hive while the server holds the second, then lets the second go and reads it.
async fn first_while_held(mut items: api::ItemStream<types::HiveEvent>, release: &Notify) {
    let first = tokio::time::timeout(HELD, items.next()).await.expect("the first hive, held");
    assert_eq!(first.map(Result::unwrap), Some(hive("a", 1)));
    release.notify_one();
    assert_eq!(items.next().await.map(Result::unwrap), Some(hive("a", 2)));
}

/// A server that answers `200` with `media` and 64 chunks of 1 KiB of spaces. `sent` counts the chunks.
fn endless(media: &'static str, sent: &Arc<AtomicUsize>) -> api::Client {
    let sent = Arc::clone(sent);
    let transport = support::loopback(move |_: honig::Request| {
        let sent = Arc::clone(&sent);
        let spaces = futures_util::stream::repeat_with(move || {
            sent.fetch_add(1, Ordering::Relaxed);
            Ok(Bytes::from_static(&[b' '; 1024]))
        })
        .take(64);
        let mut resp = new_response(StatusCode::OK);
        resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(media));
        *resp.body_mut() = Body::stream(ByteStream::chunks(spaces, None));
        std::future::ready(resp)
    });
    api::Client::new("", transport).unwrap().max_body_bytes(4096)
}

#[tokio::test]
async fn a_response_past_the_limit_of_the_client_fails_the_call() {
    let sent = Arc::new(AtomicUsize::new(0));
    let batch = api::Items::from(vec![hive("a", 1)]);
    let answer = endless("application/json", &sent).hive_batch(batch).await;
    assert!(matches!(answer, Err(api::ClientError::TooLarge(4096))), "{answer:?}");
    assert!(sent.load(Ordering::Relaxed) <= 5, "the limit and one chunk more were read");
}

/// Asserts that `items` fail once with the limit of 4 KiB and then end, after the limit and one chunk more.
async fn ends_past_the_limit(mut items: api::ItemStream<types::HiveEvent>, sent: &AtomicUsize) {
    let mut next = async || tokio::time::timeout(Duration::from_secs(1), items.next()).await;
    let first = next().await;
    assert!(matches!(first, Ok(Some(Err(api::ClientError::TooLarge(4096))))), "{first:?}");
    assert!(matches!(next().await, Ok(None)), "the stream ends and does not reconnect");
    assert!(sent.load(Ordering::Relaxed) <= 5, "the limit and one chunk more were read");
}

#[tokio::test]
async fn an_item_past_the_limit_of_the_client_ends_the_stream() {
    let sent = Arc::new(AtomicUsize::new(0));
    let Ok(api::Streamed::Stream(events)) = endless("text/event-stream", &sent).hive_stream("a".to_owned()).await
    else {
        panic!()
    };
    ends_past_the_limit(events, &sent).await;
    let sent = Arc::new(AtomicUsize::new(0));
    let Ok(api::Streamed::Stream(lines)) = endless("application/jsonl", &sent).hive_lines("a".to_owned()).await else {
        panic!()
    };
    ends_past_the_limit(lines, &sent).await;
}
