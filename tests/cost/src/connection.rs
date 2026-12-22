//! One request over a connection: hyper's client and server on an in-memory pipe, over HTTP/1.1 or HTTP/2.
//!
//! The other modules call the server without a connection. Here hyper frames both bodies, so a change to how a server
//! reads or writes them shows. The client is counted too, and is the same whatever the server does.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response, Uri, Version, header};
use bench_support::Work;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::{client, server};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;
use tokio::io::DuplexStream;
use tokio::runtime::Runtime;

/// The bytes that the pipe holds in each direction.
const PIPE: usize = 64 << 10;

/// The client's side of an open connection.
enum Client {
    Http1(client::conn::http1::SendRequest<Body>),
    Http2(client::conn::http2::SendRequest<Body>),
}

impl Client {
    /// Connects to `service` over `version`.
    async fn connect(service: Router, version: Version) -> hyper::Result<Self> {
        let (client_io, server_io) = tokio::io::duplex(PIPE);
        let client_io: TokioIo<DuplexStream> = TokioIo::new(client_io);
        let (io, service) = (TokioIo::new(server_io), TowerToHyperService::new(service));
        if version == Version::HTTP_2 {
            tokio::spawn(server::conn::http2::Builder::new(TokioExecutor::new()).serve_connection(io, service));
            let (sender, connection) = client::conn::http2::handshake(TokioExecutor::new(), client_io).await?;
            tokio::spawn(connection);
            return Ok(Self::Http2(sender));
        }
        tokio::spawn(server::conn::http1::Builder::new().serve_connection(io, service));
        let (sender, connection) = client::conn::http1::handshake(client_io).await?;
        tokio::spawn(connection);
        Ok(Self::Http1(sender))
    }

    async fn send(&mut self, mut request: Request<Body>) -> hyper::Result<Response<Incoming>> {
        match self {
            Self::Http1(sender) => {
                sender.ready().await?;
                sender.send_request(request).await
            }
            Self::Http2(sender) => {
                // HTTP/2 sends the host as `:authority`, which hyper takes from the URI.
                request.headers_mut().remove(header::HOST);
                let target = format!("http://localhost{}", request.uri());
                *request.uri_mut() = target.parse::<Uri>().unwrap_or_default();
                sender.ready().await?;
                sender.send_request(request).await
            }
        }
    }

    /// Sends `request` and collects its whole response. Returns whether it succeeded.
    async fn succeeds(&mut self, request: Request<Body>) -> hyper::Result<bool> {
        let response = self.send(request).await?;
        let success = response.status().is_success();
        let mut body = response.into_body();
        while let Some(frame) = body.frame().await {
            std::hint::black_box(frame?);
        }
        Ok(success)
    }
}

/// The work of one `request` to `service` on `runtime`, over a connection that has already answered one.
///
/// # Panics
/// The server does not answer it with a success.
pub(crate) fn work(
    runtime: Runtime,
    service: Router,
    version: Version,
    request: impl Fn() -> Request<Body> + 'static,
) -> Work {
    let mut client = runtime.block_on(Client::connect(service, version)).expect("a connection");
    let mut once = move || assert_eq!(runtime.block_on(client.succeeds(request())).ok(), Some(true), "a success");
    once();
    Box::new(once)
}
