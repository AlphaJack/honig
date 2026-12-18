//! How many allocations one WebSocket connection takes under hyper: the handshake, ten echoed messages and the closing
//! handshake. A global allocator counts them on a single-threaded runtime, so the number is exact. It is its own test
//! binary because the allocator is process-wide.

use std::convert::Infallible;

use bench_support::counting::{self, Counting};
use honig::websocket::hyper::Handoff;
use honig::websocket::serve;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

#[global_allocator]
static ALLOC: Counting = Counting;

const HANDSHAKE: &[u8] = b"GET /ws HTTP/1.1\r\nHost: shop.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";
/// A masked text frame `order` with the mask `0 0 0 0`.
const ORDER: &[u8] = b"\x81\x85\0\0\0\0order";
/// A masked close frame with the code 1000.
const CLOSE: &[u8] = b"\x88\x82\0\0\0\0\x03\xe8";

#[derive(Clone)]
struct Echo;

impl<B> tower_service::Service<http::Request<B>> for Echo
where
    B: http_body::Body<Data = bytes::Bytes> + Send + Unpin + 'static,
    B::Error: std::fmt::Display,
{
    type Response = honig::Response;
    type Error = Infallible;
    type Future = std::future::Ready<Result<honig::Response, Infallible>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Infallible>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: http::Request<B>) -> Self::Future {
        let answer = serve(req, 1 << 16, |mut socket| async move {
            while let Some(Ok(message)) = socket.recv().await {
                if socket.send(message).await.is_err() {
                    break;
                }
            }
        });
        std::future::ready(Ok(answer.unwrap_or_else(|e| e.response())))
    }
}

/// Reads exactly `n` bytes, or up to the end of the head when `n` is zero.
async fn read(client: &mut DuplexStream, buf: &mut [u8], n: usize) {
    if n > 0 {
        client.read_exact(&mut buf[..n]).await.unwrap();
        return;
    }
    let mut at = 0;
    while !buf[..at].ends_with(b"\r\n\r\n") {
        at += client.read(&mut buf[at..=at]).await.unwrap();
    }
}

/// Runs one connection and returns its allocations and the most bytes held at once.
async fn connection() -> (u64, isize) {
    let (mut client, server) = tokio::io::duplex(1 << 16);
    let mut buf = [0u8; 1024];
    let mark = counting::start();
    let service = TowerToHyperService::new(Handoff::new(Echo, TokioExecutor::new()));
    let conn = tokio::spawn(async move {
        let conn = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(server), service);
        let _ignored = conn.with_upgrades().await;
    });
    client.write_all(HANDSHAKE).await.unwrap();
    read(&mut client, &mut buf, 0).await;
    for _ in 0..10 {
        client.write_all(ORDER).await.unwrap();
        read(&mut client, &mut buf, 7).await;
        assert_eq!(&buf[..7], b"\x81\x05order");
    }
    client.write_all(CLOSE).await.unwrap();
    read(&mut client, &mut buf, 4).await;
    client.shutdown().await.unwrap();
    assert_eq!(client.read(&mut buf).await.unwrap(), 0);
    conn.await.unwrap();
    mark.stop()
}

#[test]
fn a_websocket_connection_takes_few_allocations() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(connection());
    let (allocations, peak) = runtime.block_on(connection());
    println!("allocations {allocations}, peak {peak} bytes");
    assert!(allocations <= 59, "{allocations}");
}
