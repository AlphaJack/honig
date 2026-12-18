//! hyper's upgrades, HTTP/1.1 `101` and HTTP/2 `CONNECT`, as the two bodies of a socket.

use std::pin::Pin;
use std::task::{Context, Poll, ready};

use bytes::Bytes;
use hyper::rt::{Executor, Read, ReadBuf, Write};
use hyper::upgrade::{OnUpgrade, Upgraded};
use tower_service::Service;

use super::handshake::is_upgrade;
use super::socket::{AfterUpgrade, Writer, queue};
use crate::{Body, ClientError};

/// How many bytes one read from the connection takes at most.
const READ: usize = 16 * 1024;

/// Returns a layer that lets a service accept WebSockets under hyper or axum, over HTTP/1.1 and HTTP/2.
///
/// hyper hands over the bytes after `101 Switching Protocols`, and the stream of an extended `CONNECT` over HTTP/2
/// (with `http2::Builder::enable_connect_protocol`), as an upgrade and not as bodies. Such a request reaches the
/// service with those bytes beside its body, which a socket takes and any other route leaves. When the service
/// accepts, the body of its answer is written to the connection by a task on `executor`.
///
/// hyper hands over an HTTP/1.1 connection only when it serves it with `with_upgrades()`, as in
/// `http1::Builder::new().serve_connection(io, service).with_upgrades()`. Without it the connection ends after `101`,
/// and the task logs an error.
pub const fn hyper_upgrades<E>(executor: E) -> HyperUpgradesLayer<E> {
    HyperUpgradesLayer { executor }
}

/// The layer of [`hyper_upgrades`].
#[derive(Debug, Clone)]
pub struct HyperUpgradesLayer<E> {
    executor: E,
}

impl<S, E: Clone> tower_layer::Layer<S> for HyperUpgradesLayer<E> {
    type Service = HyperUpgrades<S, E>;

    fn layer(&self, inner: S) -> Self::Service {
        HyperUpgrades::new(inner, self.executor.clone())
    }
}

/// A service whose upgrades carry WebSockets, from [`HyperUpgrades::new`]: those after `101` over HTTP/1.1 and those of
/// an extended `CONNECT` over HTTP/2, as [`hyper_upgrades`] describes.
#[derive(Debug, Clone)]
pub struct HyperUpgrades<S, E> {
    inner: S,
    executor: E,
}

impl<S, E> HyperUpgrades<S, E> {
    /// Wraps `inner`: the connection of each upgrade that it accepts runs on `executor`, such as
    /// `hyper_util::rt::TokioExecutor`.
    pub const fn new(inner: S, executor: E) -> Self {
        Self { inner, executor }
    }
}

/// The body of a request under hyper, with the errors of a client.
#[derive(Debug)]
pub struct Inbound<B>(B);

impl<B> http_body::Body for Inbound<B>
where
    B: http_body::Body<Data = Bytes> + Unpin,
    B::Error: std::fmt::Display,
{
    type Data = Bytes;
    type Error = ClientError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, ClientError>>> {
        Pin::new(&mut self.get_mut().0)
            .poll_frame(cx)
            .map(|f| f.map(|f| f.map_err(|e| ClientError::Transport(e.to_string()))))
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.0.size_hint()
    }
}

impl<S, E, B> Service<http::Request<B>> for HyperUpgrades<S, E>
where
    S: Service<http::Request<Inbound<B>>, Response = crate::Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
    E: Executor<Connection> + Clone + Send + 'static,
    B: Send + 'static,
{
    type Response = crate::Response;
    type Error = S::Error;
    type Future = crate::BoxFuture<'static, Result<crate::Response, S::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: http::Request<B>) -> Self::Future {
        if !is_upgrade(&req) {
            return Box::pin(self.inner.call(req.map(Inbound)));
        }
        let version = req.version();
        let on_upgrade = hyper::upgrade::on(&mut req);
        let (to_session, from_peer) = queue();
        req.extensions_mut().insert(AfterUpgrade(crate::ByteStream::new(from_peer)));
        let pending = self.inner.call(req.map(Inbound));
        let executor = self.executor.clone();
        Box::pin(async move {
            let resp = pending.await?;
            // `101` over HTTP/1.1; `2xx` to an extended `CONNECT`, which hyper's HTTP/2 hands over as an upgrade too.
            let accepted = resp.status() == http::StatusCode::SWITCHING_PROTOCOLS
                || (version >= http::Version::HTTP_2 && resp.status().is_success());
            if !accepted {
                return Ok(resp);
            }
            let (head, body) = resp.into_parts();
            executor.execute(Connection::new(on_upgrade, to_session, body, version));
            Ok(http::Response::from_parts(head, Body::default()))
        })
    }
}

/// How long the peer of an HTTP/2 stream has to end its side once the session's last frame is out.
const PEER_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Copies an upgraded connection into the session and the session's frames back out.
///
/// Over HTTP/1.1 it ends once the session's last frame is out: the server closes the connection first (RFC 6455 section
/// 7.1.1). Over HTTP/2 it ends once the peer has also ended its side of the stream, or 5 seconds after that last frame
/// when the peer has not: dropping the stream earlier resets it before the peer has read it.
pub(crate) struct Connection {
    on_upgrade: Option<OnUpgrade>,
    io: Option<Upgraded>,
    to_session: Option<Writer>,
    frames: Body,
    /// A frame being written and how much of it is out.
    writing: Option<(Bytes, usize)>,
    frames_done: bool,
    written: bool,
    /// The peer ended its side of the connection.
    peer_done: bool,
    /// The HTTP version of the request: a stream of HTTP/2 or later waits for the peer to end its side.
    version: http::Version,
    /// The deadline of the peer once the last frame is out.
    closing: Option<crate::transport::Sleep>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").field("frames_done", &self.frames_done).finish_non_exhaustive()
    }
}

impl Connection {
    fn new(on_upgrade: OnUpgrade, to_session: Writer, frames: Body, version: http::Version) -> Self {
        Self {
            on_upgrade: Some(on_upgrade),
            io: None,
            to_session: Some(to_session),
            frames,
            writing: None,
            frames_done: false,
            written: false,
            peer_done: false,
            version,
            closing: None,
        }
    }

    /// Moves bytes from the connection into the session, and drops them once the session is gone. Returns `Ready`
    /// once the peer ends its side.
    fn poll_read(&mut self, io: &mut Upgraded, cx: &mut Context<'_>) -> Poll<()> {
        loop {
            if let Some(tx) = self.to_session.as_ref()
                && ready!(tx.poll_room(cx)).is_err()
            {
                self.to_session = None;
            }
            let mut buf = [0; READ];
            let mut read = ReadBuf::new(&mut buf);
            match ready!(Pin::new(&mut *io).poll_read(cx, read.unfilled())) {
                Ok(()) if !read.filled().is_empty() => {
                    if let Some(tx) = self.to_session.as_ref() {
                        tx.push(read.filled());
                    }
                }
                Ok(()) | Err(_) => {
                    self.to_session = None;
                    self.peer_done = true;
                    return Poll::Ready(());
                }
            }
        }
    }

    /// Writes the session's frames to the connection. Returns `Ready` once they end and the connection is shut.
    fn poll_write(&mut self, io: &mut Upgraded, cx: &mut Context<'_>) -> Poll<()> {
        loop {
            if let Some((frame, sent)) = self.writing.as_mut() {
                match ready!(Pin::new(&mut *io).poll_write(cx, &frame[*sent..])) {
                    Ok(0) | Err(_) => return Poll::Ready(()),
                    Ok(n) => *sent += n,
                }
                if *sent == frame.len() {
                    self.writing = None;
                }
                continue;
            }
            if self.frames_done {
                let _ignored = ready!(Pin::new(&mut *io).poll_shutdown(cx));
                return Poll::Ready(());
            }
            match ready!(http_body::Body::poll_frame(Pin::new(&mut self.frames), cx)) {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        self.writing = Some((data, 0));
                    }
                }
                Some(Err(_)) | None => {
                    let _ignored = ready!(Pin::new(&mut *io).poll_flush(cx));
                    self.frames_done = true;
                }
            }
        }
    }
}

impl Future for Connection {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        if let Some(on_upgrade) = this.on_upgrade.as_mut() {
            match ready!(Pin::new(on_upgrade).poll(cx)) {
                Ok(io) => this.io = Some(io),
                Err(e) => {
                    if e.is_user() {
                        tracing::error!(error = %e, "hyper serves the connection without `with_upgrades()`");
                    }
                    return Poll::Ready(());
                }
            }
            this.on_upgrade = None;
        }
        let Some(mut io) = this.io.take() else { return Poll::Ready(()) };
        if !this.peer_done {
            let _peer_open = this.poll_read(&mut io, cx);
        }
        if !this.written {
            this.written = this.poll_write(&mut io, cx).is_ready();
        }
        this.io = Some(io);
        if !this.written {
            return Poll::Pending;
        }
        if this.peer_done || this.version < http::Version::HTTP_2 {
            return Poll::Ready(());
        }
        let closing = this.closing.get_or_insert_with(|| crate::transport::sleep(PEER_CLOSE_WAIT));
        Pin::new(closing).poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use http::{Method, StatusCode, Version, header};
    use tower::ServiceExt;

    use super::*;

    /// Drops each connection: a request that no hyper connection brought has no upgrade to run.
    #[derive(Clone)]
    struct NoConnections;

    impl Executor<Connection> for NoConnections {
        fn execute(&self, _: Connection) {}
    }

    /// A route that takes no request: the shop is closed for stocktaking.
    #[derive(Clone)]
    struct Closed;

    impl<B> Service<http::Request<B>> for Closed {
        type Response = crate::Response;
        type Error = &'static str;
        type Future = std::future::Ready<Result<crate::Response, &'static str>>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), &'static str>> {
            Poll::Ready(Err("closed for stocktaking"))
        }

        fn call(&mut self, _: http::Request<B>) -> Self::Future {
            std::future::ready(Err("closed for stocktaking"))
        }
    }

    /// The upgrades are ready only when the route is.
    #[test]
    fn the_upgrades_are_ready_when_the_route_is() {
        let mut upgrades = HyperUpgrades::new(Closed, NoConnections);
        let ready = crate::block_on(ServiceExt::<http::Request<()>>::ready(&mut upgrades)).map(|_| ());
        assert_eq!(ready, Err("closed for stocktaking"));
    }

    /// Returns the status and body of the answer `status` with a body, which the route gives to a WebSocket request over
    /// `version`.
    fn answer(version: Version, status: StatusCode) -> (StatusCode, Bytes) {
        let route = tower::service_fn(move |_: http::Request<Inbound<()>>| async move {
            let mut resp = http::Response::new(Body::new("3 chairs in stock"));
            *resp.status_mut() = status;
            Ok::<_, Infallible>(resp)
        });
        let req = if version >= Version::HTTP_2 {
            http::Request::builder().method(Method::CONNECT).uri("https://shop.example/stock")
        } else {
            http::Request::get("/stock").header(header::CONNECTION, "Upgrade").header(header::UPGRADE, "websocket")
        };
        let req = req.version(version).body(()).unwrap();
        let resp = crate::block_on(HyperUpgrades::new(route, NoConnections).oneshot(req)).unwrap();
        (resp.status(), Bytes::copy_from_slice(resp.body().bytes()))
    }

    /// The answer that opens a socket hands its body to the connection: `101` over HTTP/1.1, any `2xx` over HTTP/2. Any
    /// other answer keeps its body.
    #[test]
    fn only_an_answer_that_opens_a_socket_gives_up_its_body() {
        for (version, status, kept) in [
            (Version::HTTP_11, StatusCode::SWITCHING_PROTOCOLS, false),
            (Version::HTTP_11, StatusCode::OK, true),
            (Version::HTTP_2, StatusCode::OK, false),
            (Version::HTTP_2, StatusCode::NOT_FOUND, true),
        ] {
            let body = if kept { Bytes::from_static(b"3 chairs in stock") } else { Bytes::new() };
            assert_eq!(answer(version, status), (status, body), "{status} over {version:?}");
        }
    }
}
