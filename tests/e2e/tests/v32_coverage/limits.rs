//! The limits of the coverage server and client: `max_pattern_time` on a request, a response and a streamed item,
//! and the body limit with its 413 over HTTP/1.1 and HTTP/2.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use e2e::v32_coverage::api::{self, operations as ops};
use honig::__private::{new_request, new_response};
use honig::http::{HeaderValue, Request, StatusCode, Version, header};
use honig::{Body, Streamed};
use hyper::body::Frame;

use super::{Products, support};

/// A `pattern` match that runs past `max_pattern_time` refuses its value with 400. Without the limit this match takes
/// seconds.
#[tokio::test]
async fn a_match_past_max_pattern_time_refuses_the_body() {
    let service = api::Server::new(Products::default()).max_pattern_time(Duration::from_millis(10)).into_service();
    let lot = "A".repeat(30);
    let body = format!(r#"{{"name": "Honey", "kind": "jar", "lot": "{lot}"}}"#);
    let mut req = new_request("POST", "/v1/products".to_owned(), vec![]).unwrap();
    *req.body_mut() = Body::from(body.into_bytes());
    req.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
    req.headers_mut().insert("authorization", HeaderValue::from_static("Bearer t"));
    let start = Instant::now();
    let resp = service.handle(req).await;
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = String::from_utf8_lossy(resp.body().bytes()).into_owned();
    assert!(body.contains("max_pattern_time"), "{body}");
}

/// A client whose server answers with a product of a slow `lot`: one JSON Lines item for the list, JSON for one.
fn client_of_slow_products() -> api::Client {
    let client = api::Client::new(
        "",
        support::loopback(|req: api::Request| async move {
            let product = format!(r#"{{"id": 7, "name": "Honey", "kind": "jar", "lot": "{}"}}"#, "A".repeat(30));
            let streamed = req.uri().path().ends_with("/products");
            let (media, body) =
                if streamed { ("application/jsonl", format!("{product}\n")) } else { ("application/json", product) };
            let mut resp = new_response(StatusCode::OK);
            resp.headers_mut().insert("content-type", HeaderValue::from_static(media));
            *resp.body_mut() = Body::from(body.into_bytes());
            resp
        }),
    );
    client.unwrap().with_bearer("t").max_pattern_time(Duration::from_millis(10))
}

/// A `pattern` match of a response that runs past the client's `max_pattern_time` fails the call. Without the limit
/// this match takes seconds.
#[tokio::test]
async fn a_match_past_max_pattern_time_fails_the_call() {
    let start = Instant::now();
    let fetched = client_of_slow_products().get_product(ops::get_product::Params::new(7)).await;
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    let e = fetched.unwrap_err().to_string();
    assert!(e.contains("max_pattern_time"), "{e}");
}

/// A `pattern` match of a streamed item that runs past the client's `max_pattern_time` fails that item.
#[tokio::test]
async fn a_match_past_max_pattern_time_fails_the_item() {
    let start = Instant::now();
    let streamed = client_of_slow_products().list_products_stream(ops::list_products::Params::new()).await.unwrap();
    let Streamed::Stream(mut items) = streamed else { panic!("the answer is the stream") };
    let item = items.recv().await.unwrap();
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    let e = item.unwrap_err().to_string();
    assert!(e.contains("max_pattern_time"), "{e}");
}

/// Over HTTP/1.1 a client that still sends a body past the limit reads the 413, not a broken pipe: the server reads on
/// for a while before it answers and closes.
#[tokio::test]
async fn a_body_past_the_limit_gets_its_413_over_http1() {
    let service = api::Server::new(Products::default()).max_body_bytes(1 << 20).into_service();
    let router = axum::Router::new().fallback_service(service);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/products", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let body = format!(r#"{{"name": "{}", "kind": "jar"}}"#, "x".repeat(3_000_000));
    let client = reqwest::Client::builder().http1_only().build().unwrap();
    for _ in 0..20 {
        let sent = client
            .post(&url)
            .bearer_auth("t")
            .header("content-type", "application/json")
            .body(body.clone())
            .send()
            .await;
        assert_eq!(sent.map(|r| r.status().as_u16()).map_err(|e| format!("{e:?}")), Ok(413));
    }
}

/// A body that counts the bytes the server reads of it.
struct Counted {
    left: usize,
    read: Arc<AtomicUsize>,
}

impl hyper::body::Body for Counted {
    type Data = bytes::Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<bytes::Bytes>, Self::Error>>> {
        let n = self.left.min(1 << 16);
        if n == 0 {
            return Poll::Ready(None);
        }
        self.left -= n;
        self.read.fetch_add(n, Ordering::Relaxed);
        Poll::Ready(Some(Ok(Frame::data(bytes::Bytes::from(vec![b' '; n])))))
    }
}

/// A declared `Content-Length` past the limit is read on before the 413 too, so the client still sending reads it.
#[tokio::test]
async fn a_declared_length_past_the_limit_is_read_on_before_its_413() {
    let service = api::Server::new(Products::default()).max_body_bytes(1 << 20).into_service();
    assert_eq!(read_of_a_refused_body(service).await, 3 << 20);
}

/// A body that sends one frame past any small limit and then never more. It counts itself in `stalled` once the server
/// waits for its next frame.
struct Stalled {
    sent: bool,
    stalled: Arc<AtomicUsize>,
}

impl hyper::body::Body for Stalled {
    type Data = bytes::Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<bytes::Bytes>, Self::Error>>> {
        if self.sent {
            self.stalled.fetch_add(1, Ordering::Relaxed);
            return Poll::Pending;
        }
        self.sent = true;
        Poll::Ready(Some(Ok(Frame::data(bytes::Bytes::from(vec![b' '; 1 << 16])))))
    }
}

/// Returns a `createProduct` request with `body` and a declared length of `length` bytes.
fn create_product<B>(body: B, length: Option<usize>) -> Request<B> {
    let mut request = Request::post("/v1/products")
        .header("host", "localhost")
        .header(header::AUTHORIZATION, "Bearer t")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(length) = length {
        request = request.header(header::CONTENT_LENGTH, length);
    }
    request.body(body).unwrap()
}

/// Returns how much of a 3 MiB body past the limit the service reads before its 413.
async fn read_of_a_refused_body<S>(service: S) -> usize
where
    S: tower::Service<Request<Counted>, Response = honig::Response, Error = Infallible>,
{
    use tower::ServiceExt as _;
    let read = Arc::new(AtomicUsize::new(0));
    let counted = Counted { left: 3 << 20, read: Arc::clone(&read) };
    let response = service.oneshot(create_product(counted, Some(3 << 20))).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    read.load(Ordering::Relaxed)
}

/// One server reads on 1024 refused bodies at a time. The next one is not read on, until one of them ends.
#[tokio::test]
async fn a_server_reads_on_at_most_1024_refused_bodies_at_once() {
    use tower::ServiceExt as _;
    const DRAINS: usize = 1024;
    let service = api::Server::new(Products::default()).max_body_bytes(1 << 10).into_service();
    let stalled = Arc::new(AtomicUsize::new(0));
    let draining: Vec<_> = (0..DRAINS)
        .map(|_| {
            let body = Stalled { sent: false, stalled: Arc::clone(&stalled) };
            tokio::spawn(service.clone().oneshot(create_product(body, None)))
        })
        .collect();
    while stalled.load(Ordering::Relaxed) < DRAINS {
        tokio::task::yield_now().await;
    }
    assert_eq!(read_of_a_refused_body(service.clone()).await, 1 << 16, "the first frame only");
    for task in &draining {
        task.abort();
    }
    for task in draining {
        assert!(task.await.is_err_and(|e| e.is_cancelled()));
    }
    assert_eq!(read_of_a_refused_body(service).await, 2 << 16, "the first frame and one more, past four limits");
}

/// A 413 over HTTP/1 closes the connection. Over HTTP/2 it does not: `Connection` is a header of HTTP/1.
#[tokio::test]
async fn only_an_http1_413_closes_the_connection() {
    use tower::ServiceExt as _;
    let service = api::Server::new(Products::default()).max_body_bytes(16).into_service();
    for (version, close) in [(Version::HTTP_11, true), (Version::HTTP_2, false)] {
        let request = Request::post("/v1/products")
            .version(version)
            .header("host", "localhost")
            .header(header::AUTHORIZATION, "Bearer t")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, 32)
            .body(http_body_util::Full::new(bytes::Bytes::from(vec![b'a'; 32])))
            .unwrap();
        let response = service.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(response.headers().contains_key(header::CONNECTION), close, "{version:?}");
    }
}

/// `max_body_bytes_for` sets the limit of one operation, lower or higher than the limit of the server.
#[tokio::test]
async fn one_operation_takes_a_body_limit_of_its_own() {
    use tower::ServiceExt as _;
    let service = api::Server::new(Products::default())
        .max_body_bytes(1 << 10)
        .max_body_bytes_for(ops::Operation::CreateProduct, 16)
        .max_body_bytes_for(ops::Operation::AppendBlob, 1 << 20)
        .into_service();
    let product = r#"{"name": "jar", "kind": "jar"}"#;
    let request = Request::post("/v1/products")
        .header("host", "localhost")
        .header(header::AUTHORIZATION, "Bearer t")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, product.len())
        .body(http_body_util::Full::new(bytes::Bytes::from_static(product.as_bytes())))
        .unwrap();
    assert_eq!(service.clone().oneshot(request).await.unwrap().status(), StatusCode::PAYLOAD_TOO_LARGE);
    let exact = api::Server::new(Products::default())
        .max_body_bytes_for(ops::Operation::CreateProduct, product.len())
        .into_service();
    let request = Request::post("/v1/products")
        .header("host", "localhost")
        .header(header::AUTHORIZATION, "Bearer t")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, product.len())
        .body(http_body_util::Full::new(bytes::Bytes::from_static(product.as_bytes())))
        .unwrap();
    assert_ne!(exact.oneshot(request).await.unwrap().status(), StatusCode::PAYLOAD_TOO_LARGE, "a body of the limit");
    let frames = [vec![b'a'; 1 << 10], vec![b'b'; 1 << 10]].map(|f| Ok::<_, Infallible>(Frame::data(f.into())));
    let request = Request::post("/blobs/1")
        .header("host", "localhost")
        .header(header::AUTHORIZATION, "Bearer t")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(http_body_util::StreamBody::new(futures_util::stream::iter(frames)))
        .unwrap();
    let response = service.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
    assert_eq!(body, r#"{"bytes":2048}"#);
}
