//! `HyperUpgrades` under a real hyper connection.

use std::convert::Infallible;

use honig::Body;
use honig::websocket::{HyperUpgrades, Inbound};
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
        hyper_util::service::TowerToHyperService::new(HyperUpgrades::new(route, hyper_util::rt::TokioExecutor::new()));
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
