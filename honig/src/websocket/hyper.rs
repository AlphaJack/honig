//! hyper's upgrades, HTTP/1.1 `101` and HTTP/2 `CONNECT`, as the two bodies of a socket.

use std::pin::Pin;
use std::task::{Context, Poll, ready};

use bytes::Bytes;
use futures_util::StreamExt;
use hyper::rt::{Executor, Read, ReadBuf, Write};
use hyper::upgrade::{OnUpgrade, Upgraded};
use tower_service::Service;

use super::handshake::is_upgrade;
use super::socket::{Writer, queue};
use crate::{Body, ClientError};

/// How many bytes one read from the connection takes at most.
const READ: usize = 16 * 1024;

/// Returns a layer that lets a service accept WebSockets under hyper or axum, over HTTP/1.1 and HTTP/2.
///
/// hyper hands over the bytes after `101 Switching Protocols`, and the stream of an extended `CONNECT` over HTTP/2
/// (with `http2::Builder::enable_connect_protocol`), as an upgrade and not as bodies. Such a request reaches the
/// service with a body that brings those bytes. When the service accepts, the body of its answer is written to the
/// connection by a task on `executor`. Other requests pass as they are.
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

/// The body of a request: the client's own, or the bytes of an upgraded connection.
#[derive(Debug)]
pub enum Inbound<B> {
    /// Not an upgrade.
    Http(B),
    /// The bytes after `101`.
    Upgraded(crate::ByteStream),
}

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
        match self.get_mut() {
            Self::Http(body) => {
                Pin::new(body).poll_frame(cx).map(|f| f.map(|f| f.map_err(|e| ClientError::Transport(e.to_string()))))
            }
            Self::Upgraded(bytes) => bytes.poll_next_unpin(cx).map(|chunk| chunk.map(crate::source::data_frame)),
        }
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
    type Future = crate::Pending<'static, Result<crate::Response, S::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: http::Request<B>) -> Self::Future {
        if !is_upgrade(&req) {
            let req = req.map(Inbound::Http);
            return Box::pin(self.inner.call(req));
        }
        let version = req.version();
        let on_upgrade = hyper::upgrade::on(&mut req);
        let (to_session, from_peer) = queue();
        let req = req.map(|_| Inbound::Upgraded(crate::ByteStream::new(from_peer)));
        let pending = self.inner.call(req);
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
            executor.execute(Connection::new(on_upgrade, to_session, body));
            Ok(http::Response::from_parts(head, Body::default()))
        })
    }
}

/// Copies an upgraded connection into the session and the session's frames back out.
///
/// It ends once the session's last frame is out and the peer has ended its side. A peer that never ends it keeps the
/// connection running: put a timeout around it on your executor to bound that.
pub struct Connection {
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
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").field("frames_done", &self.frames_done).finish_non_exhaustive()
    }
}

/// Returns the bytes that will arrive on an upgraded HTTP/1.1 connection, and what starts copying them.
///
/// A client calls it after `101` with `hyper::upgrade::on(&mut response)`, passes the bytes to
/// [`Opening::finish`](super::Opening::finish), and runs [`Upgrade::connection`] with the frames that it returns.
pub fn upgraded(on_upgrade: OnUpgrade) -> (Upgrade, crate::ByteStream) {
    let (to_session, from_peer) = queue();
    (Upgrade { on_upgrade, to_session }, crate::ByteStream::new(from_peer))
}

/// An HTTP/1.1 upgrade whose bytes go to a socket, from [`upgraded`].
#[derive(Debug)]
pub struct Upgrade {
    on_upgrade: OnUpgrade,
    to_session: Writer,
}

impl Upgrade {
    /// Returns the task that copies the connection: the bytes that arrive to the socket and `frames` out. Run it on
    /// your executor.
    pub fn connection(self, frames: Body) -> Connection {
        Connection::new(self.on_upgrade, self.to_session, frames)
    }
}

impl Connection {
    fn new(on_upgrade: OnUpgrade, to_session: Writer, frames: Body) -> Self {
        Self {
            on_upgrade: Some(on_upgrade),
            io: None,
            to_session: Some(to_session),
            frames,
            writing: None,
            frames_done: false,
            written: false,
            peer_done: false,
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
                Err(_) => return Poll::Ready(()),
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
        // RFC 6455 section 7.1.1: the side that closes the connection first is the server, and the client waits for
        // it. Dropping the connection after the last frame would reset an HTTP/2 stream before the peer has read it.
        if this.written && this.peer_done { Poll::Ready(()) } else { Poll::Pending }
    }
}
