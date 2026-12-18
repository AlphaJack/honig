//! `Handoff` under a real hyper connection.

use std::convert::Infallible;

use honig::Body;
use honig::websocket::hyper::{Handoff, Inbound};
use honig::websocket::{Message, serve};
use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// A WebSocket upgrade to `/products`, which opens no socket.
const UPGRADE: &[u8] =
    b"GET /products HTTP/1.1\r\nHost: shop.example.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";

/// A route that opens no socket reads its body and answers, though the request asks for an upgrade.
#[tokio::test]
async fn a_route_that_opens_no_socket_answers_an_upgrade_request() {
    let route = tower::service_fn(|req: http::Request<Inbound<Incoming>>| async move {
        let body = req.into_body().collect().await.expect("the body of a GET ends").to_bytes();
        let status = if body.is_empty() { http::StatusCode::NO_CONTENT } else { http::StatusCode::BAD_REQUEST };
        Ok::<_, Infallible>(http::Response::builder().status(status).body(Body::default()).unwrap())
    });
    let service =
        hyper_util::service::TowerToHyperService::new(Handoff::new(route, hyper_util::rt::TokioExecutor::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let io = hyper_util::rt::TokioIo::new(stream);
        hyper::server::conn::http1::Builder::new().serve_connection(io, service).with_upgrades().await
    });
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(UPGRADE).await.unwrap();
    let mut answer = vec![0; 64];
    let read = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut answer)).await;
    let n = read.expect("the route answers").unwrap();
    assert!(answer[..n].starts_with(b"HTTP/1.1 204"), "{}", String::from_utf8_lossy(&answer[..n]));
}

/// Returns the status line that a route answers to `request`: `204` when the body that reaches it tells its end and
/// length as hyper's body tells them, `400` when it does not.
async fn status_of_body_hints(request: &[u8], ended: bool, length: Option<u64>) -> String {
    let route = tower::service_fn(move |req: http::Request<Inbound<Incoming>>| async move {
        let body = req.body();
        let kept = http_body::Body::is_end_stream(body) == ended && http_body::Body::size_hint(body).exact() == length;
        let status = if kept { http::StatusCode::NO_CONTENT } else { http::StatusCode::BAD_REQUEST };
        Ok::<_, Infallible>(http::Response::builder().status(status).body(Body::default()).unwrap())
    });
    let service =
        hyper_util::service::TowerToHyperService::new(Handoff::new(route, hyper_util::rt::TokioExecutor::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let io = hyper_util::rt::TokioIo::new(stream);
        hyper::server::conn::http1::Builder::new().serve_connection(io, service).with_upgrades().await
    });
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(request).await.unwrap();
    let mut answer = vec![0; 64];
    let n = stream.read(&mut answer).await.unwrap();
    String::from_utf8_lossy(&answer[..n]).lines().next().unwrap_or_default().to_owned()
}

/// A request without a body reaches the route as an ended body, so the server skips reading one.
#[tokio::test]
async fn a_get_reaches_the_route_with_an_ended_body() {
    let get = b"GET /products HTTP/1.1\r\nHost: shop.example.com\r\n\r\n";
    assert_eq!(status_of_body_hints(get, true, Some(0)).await, "HTTP/1.1 204 No Content");
}

/// A body with `Content-Length` reaches the route with that length.
#[tokio::test]
async fn a_post_reaches_the_route_with_its_length() {
    let post = b"POST /products HTTP/1.1\r\nHost: shop.example.com\r\nContent-Length: 5\r\n\r\nchair";
    assert_eq!(status_of_body_hints(post, false, Some(5)).await, "HTTP/1.1 204 No Content");
}

/// Runs each connection of a socket on tokio and reports when it ends.
#[derive(Clone)]
struct Reporting(tokio::sync::mpsc::UnboundedSender<()>);

impl<F: Future<Output = ()> + Send + 'static> hyper::rt::Executor<F> for Reporting {
    fn execute(&self, connection: F) {
        let ended = self.0.clone();
        tokio::spawn(async move {
            connection.await;
            let _reported = ended.send(());
        });
    }
}

/// Over HTTP/2 the connection of a socket outlives the server's last frame until the client ends its side of the
/// stream: ending it earlier resets the stream before the client has read it.
#[tokio::test]
async fn an_http_2_socket_ends_after_the_client_ends_its_side() {
    let route = tower::service_fn(|req: http::Request<Inbound<Incoming>>| async move {
        let opened = serve(req, 1024, |mut socket| async move {
            let _sent = socket.send(Message::Text("restocked".to_owned())).await;
        });
        Ok::<_, Infallible>(opened.unwrap_or_else(|refused| refused.response()))
    });
    let (ended, mut connection_ended) = tokio::sync::mpsc::unbounded_channel();
    let service = hyper_util::service::TowerToHyperService::new(Handoff::new(route, Reporting(ended)));
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let mut http2 = hyper::server::conn::http2::Builder::new(hyper_util::rt::TokioExecutor::new());
        http2.enable_connect_protocol();
        http2.serve_connection(hyper_util::rt::TokioIo::new(server_io), service).await
    });
    let (mut client, connection) = hyper::client::conn::http2::handshake(
        hyper_util::rt::TokioExecutor::new(),
        hyper_util::rt::TokioIo::new(client_io),
    )
    .await
    .unwrap();
    tokio::spawn(connection);
    let mut req = http::Request::connect("https://shop.example.com/stock")
        .version(http::Version::HTTP_2)
        .header(http::header::SEC_WEBSOCKET_VERSION, "13")
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .unwrap();
    req.extensions_mut().insert(hyper::ext::Protocol::from_static("websocket"));
    let resp = client.send_request(req).await.unwrap();
    assert_eq!(resp.status(), http::StatusCode::OK);
    let mut stream = hyper_util::rt::TokioIo::new(hyper::upgrade::on(resp).await.unwrap());
    let mut frames = Vec::new();
    stream.read_to_end(&mut frames).await.unwrap();
    assert!(frames.windows(9).any(|w| w == b"restocked"), "{frames:?}");
    let early = tokio::time::timeout(std::time::Duration::from_millis(200), connection_ended.recv()).await;
    assert!(early.is_err(), "the connection ended while the client's side was open");
    stream.shutdown().await.unwrap();
    let ended = tokio::time::timeout(std::time::Duration::from_secs(1), connection_ended.recv()).await;
    assert_eq!(ended, Ok(Some(())), "the connection outlived the client's side");
}
