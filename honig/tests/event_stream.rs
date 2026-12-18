//! An event stream that reconnects as the WHATWG `EventSource` does. Also the records and keep-alive comments of a server.

#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

use assert_matches::assert_matches;
use honig::__private::block_on;
use honig::__private::body_response;
use honig::__private::new_request;
use honig::__private::new_response;
use honig::__private::resendable;
use honig::__private::send_streaming;
use honig::__private::status_of;
use honig::Body;
use honig::http::StatusCode;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use honig::__private::{Framing, set_items};
use honig::{BoxFuture, ByteStream, Bytes, ClientError, ItemStream, Items, Request, Response, Sse};

/// One scripted answer. It is a status, a `Content-Type` and body pieces (`None` breaks the connection). Or it is a
/// request that fails.
enum Answer {
    Stream(u16, &'static str, Vec<Option<&'static str>>),
    Fail,
}

/// Answers each request with the next scripted answer and keeps the requests.
#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Answer>>,
    sent: Mutex<Vec<Request>>,
}

impl Script {
    fn new(answers: impl IntoIterator<Item = Answer>) -> Arc<Self> {
        Arc::new(Self { answers: Mutex::new(answers.into_iter().collect()), sent: Mutex::default() })
    }

    /// The `Last-Event-ID` of each request sent.
    fn last_event_ids(&self) -> Vec<Option<String>> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.headers().get("Last-Event-ID").and_then(|v| v.to_str().ok()).map(str::to_owned))
            .collect()
    }
}

/// The first answer as a generated `<op>_stream` of a `GET` receives it.
fn open(script: &Arc<Script>) -> ItemStream<String> {
    open_with(script, "GET")
}

/// The first answer as a generated `<op>_stream` of `method` receives it.
fn open_with(script: &Arc<Script>, method: &'static str) -> ItemStream<String> {
    let req = new_request(method, "/events".to_owned(), vec![]).unwrap();
    let again = resendable(&req);
    let transport = Scripted(Arc::clone(script));
    let resp = block_on(send_streaming(&transport, req)).unwrap();
    let status = resp.status().as_u16();
    let body = resp.into_body().into_stream();
    ItemStream::new(Some(status), body, Framing::Sse).reconnecting(transport, again, undeclared)
}

/// Decodes every answer that is not the stream as a status that the description does not declare.
fn undeclared(resp: Response) -> BoxFuture<'static, Option<ClientError>> {
    let (head, body) = resp.into_parts();
    let body = body.into_parts().0;
    Box::pin(async move { Some(ClientError::UnexpectedStatus { status: head.status, headers: head.headers, body }) })
}

/// Body pieces in order. `None` breaks the connection.
fn pieces(pieces: Vec<Option<&'static str>>) -> ByteStream {
    let pieces = pieces
        .into_iter()
        .map(|p| p.map(|t| Bytes::from_static(t.as_bytes())).ok_or_else(|| ClientError::Transport("reset".into())));
    ByteStream::chunks(futures_util::stream::iter(pieces), None)
}

/// The script as a tower service: clones share it.
#[derive(Clone)]
struct Scripted(Arc<Script>);

impl tower::Service<Request> for Scripted {
    type Response = Response;
    type Error = ClientError;
    type Future = std::future::Ready<Result<Response, ClientError>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), ClientError>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request) -> Self::Future {
        self.0.sent.lock().unwrap().push(req);
        let answer = self.0.answers.lock().unwrap().pop_front();
        std::future::ready(match answer.unwrap_or(Answer::Stream(204, "", vec![])) {
            Answer::Fail => Err(ClientError::Transport("refused".into())),
            Answer::Stream(status, ct, body) => Ok(body_response(status_of(status), ct, Body::stream(pieces(body)))),
        })
    }
}

/// Every item and error until the stream ends.
fn drain(stream: &mut ItemStream<String>) -> Vec<Result<String, ClientError>> {
    std::iter::from_fn(|| block_on(stream.next())).collect()
}

const SSE: &str = "text/event-stream";

#[test]
fn a_broken_stream_resumes_after_the_last_event_and_drops_the_one_it_broke_inside() {
    let script = Script::new([
        Answer::Stream(200, SSE, vec![Some("retry: 0\nid: 1\ndata: \"a\"\n\n"), Some("id: 9\ndata: \"b"), None]),
        Answer::Stream(200, SSE, vec![Some("id: 2\ndata: \"c\"\n\n: bye\n\n")]),
    ]);
    let mut stream = open(&script);
    let got: Vec<String> = drain(&mut stream).into_iter().map(Result::unwrap).collect();
    assert_eq!(got, ["a", "c"]);
    assert_eq!(script.last_event_ids(), [None, Some("1".into()), Some("2".into())], "204 ends it");
    assert_eq!(stream.last_event_id(), "2");
    let again = &script.sent.lock().unwrap()[1];
    assert_eq!(
        (
            again.headers().get("Accept").and_then(|v| v.to_str().ok()),
            again.headers().get("Cache-Control").and_then(|v| v.to_str().ok())
        ),
        (Some(SSE), Some("no-cache"))
    );
}

/// Sending a `POST` again runs the operation again. Only an event `id` lets the server resume instead.
#[test]
fn a_post_stream_is_sent_again_only_to_resume_after_an_id() {
    let script = Script::new([
        Answer::Stream(200, SSE, vec![Some("retry: 0\ndata: \"a\"\n\n")]),
        Answer::Stream(200, SSE, vec![Some("data: \"b\"\n\n")]),
    ]);
    let got: Vec<String> = drain(&mut open_with(&script, "POST")).into_iter().map(Result::unwrap).collect();
    assert_eq!(got, ["a"]);
    assert_eq!(script.sent.lock().unwrap().len(), 1, "no second POST");

    let script = Script::new([Answer::Stream(200, SSE, vec![Some("retry: 0\ndata: \"a\"\n\n"), None])]);
    let got = drain(&mut open_with(&script, "POST"));
    assert_matches!(&got[..], [Ok(a), Err(ClientError::Transport(_))] if a == "a", "{got:?}");
    assert_eq!(script.sent.lock().unwrap().len(), 1, "a break is an error, not a second POST");

    let script = Script::new([
        Answer::Stream(200, SSE, vec![Some("retry: 0\nid: 1\ndata: \"a\"\n\n"), None]),
        Answer::Stream(200, SSE, vec![Some("data: \"b\"\n\n")]),
    ]);
    let got: Vec<String> = drain(&mut open_with(&script, "POST")).into_iter().map(Result::unwrap).collect();
    assert_eq!(got, ["a", "b"]);
    assert_eq!(script.last_event_ids(), [None, Some("1".into()), Some("1".into())], "204 ends it");
}

#[test]
fn an_id_or_retry_without_data_still_counts() {
    let script = Script::new([Answer::Stream(200, SSE, vec![Some("retry: 0\n\nid: 5\n\n")])]);
    let mut stream = open(&script);
    assert!(drain(&mut stream).is_empty());
    assert_eq!(stream.retry(), Duration::ZERO);
    assert_eq!(script.last_event_ids(), [None, Some("5".into())]);
}

#[test]
fn failed_reconnections_are_errors_until_the_budget_runs_out() {
    let script = Script::new([
        Answer::Stream(200, SSE, vec![Some("retry: 0\n\n")]),
        Answer::Fail,
        Answer::Stream(503, "text/plain", vec![Some("busy")]),
        Answer::Stream(200, SSE, vec![]),
    ]);
    let mut stream = open(&script).max_retries(2);
    let got = drain(&mut stream);
    assert_matches!(
        got[..],
        [
            Err(ClientError::Transport(_)),
            Err(ClientError::UnexpectedStatus { status: StatusCode::SERVICE_UNAVAILABLE, .. })
        ],
        "{got:?}"
    );
    assert_eq!(script.sent.lock().unwrap().len(), 3, "no third attempt");
}

/// `429 Too Many Requests` is busy as a server error is: the stream tries again.
#[test]
fn too_many_requests_is_retried() {
    let script = Script::new([
        Answer::Stream(200, SSE, vec![Some("retry: 0\n\n")]),
        Answer::Stream(429, "text/plain", vec![]),
        Answer::Stream(200, SSE, vec![Some("data: \"a\"\n\n")]),
    ]);
    let got = drain(&mut open(&script).max_retries(2));
    assert_matches!(
        &got[..],
        [Err(ClientError::UnexpectedStatus { status: StatusCode::TOO_MANY_REQUESTS, .. }), Ok(a)] if a == "a",
        "{got:?}"
    );
}

#[test]
fn another_status_or_media_type_ends_the_stream() {
    for (answer, media) in
        [(Answer::Stream(404, "text/plain", vec![]), false), (Answer::Stream(200, "text/plain", vec![]), true)]
    {
        let script = Script::new([Answer::Stream(200, SSE, vec![Some("retry: 0\n\n")]), answer]);
        let got = drain(&mut open(&script));
        match &got[..] {
            [Err(ClientError::UnexpectedMediaType { .. })] => assert!(media),
            [Err(ClientError::UnexpectedStatus { status: StatusCode::NOT_FOUND, .. })] => assert!(!media),
            other => panic!("{other:?}"),
        }
        assert_eq!(script.sent.lock().unwrap().len(), 2);
    }
}

#[test]
fn a_stream_without_its_request_ends_with_its_body() {
    let script = Script::new([Answer::Stream(200, SSE, vec![Some("data: \"a\"\n\n"), None])]);
    let mut stream = open(&script).no_reconnect();
    let got = drain(&mut stream);
    assert_matches!(&got[..], [Ok(a), Err(ClientError::Transport(_))] if a == "a", "{got:?}");
}

/// The bytes a server sends for `items`.
fn served(items: Items<String>) -> String {
    let mut resp = new_response(StatusCode::OK);
    set_items(&mut resp, SSE, items, Framing::Sse).unwrap();
    let body = block_on(resp.into_body().collect()).unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

#[test]
fn a_server_writes_ids_names_retry_and_comments() {
    let records = vec![
        Sse::Retry(Duration::from_millis(1500)),
        Sse::Event { id: Some("7".into()), event: Some("price".into()), item: "a".to_owned() },
        Sse::Comment("one\rtwo".into()),
    ];
    let body = served(Items::events(futures_util::stream::iter(records)));
    assert_eq!(body, "retry: 1500\n\nid: 7\nevent: price\ndata: \"a\"\n\n: one\n: two\n\n");
    let invalid = Sse::Event { id: Some("a\nb".into()), event: None, item: String::new() };
    let mut resp = new_response(StatusCode::OK);
    set_items(&mut resp, SSE, Items::events(futures_util::stream::iter(vec![invalid])), Framing::Sse).unwrap();
    assert_matches!(block_on(resp.into_body().collect()), Err(ClientError::Encode(_)));
}

/// Items written into one piece: an item that fails halfway sends none of its bytes. The items before it go out.
#[test]
fn an_item_that_fails_to_encode_sends_nothing_of_itself() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Price {
        low: f64,
        high: f64,
    }
    let items = vec![Price { low: 1.0, high: 2.0 }, Price { low: 1.0, high: f64::NAN }];
    let mut resp = new_response(StatusCode::OK);
    set_items(&mut resp, SSE, Items::stream(futures_util::stream::iter(items)), Framing::Sse).unwrap();
    let mut chunks = resp.into_body().into_stream();
    let first = block_on(chunks.next()).unwrap().unwrap();
    assert_eq!(&first[..], b"data: {\"low\":1.0,\"high\":2.0}\n\n");
    assert_matches!(block_on(chunks.next()), Some(Err(ClientError::Encode(_))));
}

#[test]
fn a_quiet_stream_sends_a_keep_alive_comment() {
    let quiet = Items::events(futures_util::stream::pending::<Sse<String>>());
    let mut resp = new_response(StatusCode::OK);
    set_items(&mut resp, SSE, quiet.keep_alive(Duration::from_millis(10)), Framing::Sse).unwrap();
    let first = block_on(resp.into_body().into_stream().next()).unwrap().unwrap();
    assert_eq!(&first[..], b": \n\n");
}

/// Body pieces and then a connection that stays open.
fn open_ended(pieces: &[&'static str]) -> ByteStream {
    let pieces: Vec<Result<Bytes, ClientError>> = pieces.iter().map(|p| Ok(Bytes::from_static(p.as_bytes()))).collect();
    ByteStream::chunks(futures_util::stream::iter(pieces).chain(futures_util::stream::pending()), None)
}

#[test]
fn an_event_arrives_before_the_body_ends() {
    use futures_util::FutureExt;
    let mut stream: ItemStream<String> =
        ItemStream::new(Some(200), open_ended(&["retry: 1500\ndata: \"a\"\n\n", "data: \"b"]), Framing::Sse);
    assert_eq!(stream.retry(), Duration::from_secs(3), "until the server sends one");
    assert_matches!(stream.next().now_or_never(), Some(Some(Ok(a))) if a == "a");
    assert_eq!(stream.retry(), Duration::from_millis(1500));
    assert!(stream.next().now_or_never().is_none(), "the rest of `b` has not arrived");
}

/// Records in memory go out in order, after the `retry` that the server sets.
#[test]
fn records_in_memory_follow_the_retry() {
    let records = [Sse::Item("a".to_owned()), Sse::with_id("7", "b".to_owned())];
    let body = served(Items::from_events(records).retry(Duration::from_millis(1500)));
    assert_eq!(body, "retry: 1500\n\ndata: \"a\"\n\nid: 7\ndata: \"b\"\n\n");
}

/// A byte order mark at the start of a stream is skipped, also when it arrives split across pieces.
#[test]
fn a_split_byte_order_mark_is_skipped() {
    let pieces = [&b"\xef"[..], b"\xbb", b"\xbfdata: \"a\"\n\n"].map(|p| Ok(Bytes::from_static(p)));
    let mut stream: ItemStream<String> =
        ItemStream::new(Some(200), ByteStream::chunks(futures_util::stream::iter(pieces), None), Framing::Sse);
    assert_eq!(drain(&mut stream).into_iter().map(Result::unwrap).collect::<Vec<_>>(), ["a"]);
}
