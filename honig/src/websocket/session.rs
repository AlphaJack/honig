//! The WebSocket of a generated client: opened through the client's transport, it waits for replies and reconnects.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{CloseCode, CloseFrame, Keepalive, Message, RefusedError, Socket};
use crate::ClientError;
use crate::auth::Requirement;
use crate::client::auth::{Credentials, apply_auth, resolve_auth};
use crate::client::transport::BoxTransport;
use crate::transport::Pending;

/// When a [`Session`] opens its socket again after the socket closed: at most `attempts` times between two messages,
/// the first after `retry` and each next one twice as late.
///
/// A socket that closes before a message arrives counts as a failed attempt: the next attempt goes on from it, and a
/// message gives back every attempt.
#[derive(Debug, Clone, Copy)]
struct Reconnect {
    attempts: u32,
    retry: Duration,
}

/// The attempts of a [`Session`] after each close, unless [`Session::max_retries`] sets others.
const ATTEMPTS: u32 = 5;
/// The most times that the wait between two attempts doubles.
const MAX_DOUBLINGS: u32 = 6;

impl Reconnect {
    fn allows(&self, close: Option<&CloseFrame>) -> bool {
        self.attempts > 0 && close.is_none_or(|c| c.code() != CloseCode::NORMAL)
    }
}

/// Signs a request of a handshake.
type Sign = Box<dyn Fn(crate::Request) -> Pending<'static, Result<crate::Request, ClientError>> + Send + Sync>;

/// The request of each handshake of a [`Session`]: its URI and headers, and the credentials of the socket's `security`
/// when it has one. A token source gives them afresh for each handshake, also when the socket opens again.
#[doc(hidden)]
pub struct Signer {
    uri: http::Uri,
    headers: http::HeaderMap,
    sign: Option<Sign>,
}

impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let signs = self.sign.is_some();
        f.debug_struct("Signer").field("uri", &self.uri).field("headers", &self.headers).field("signs", &signs).finish()
    }
}

impl Signer {
    /// Returns the signer of a socket that asks for no credentials: each handshake has the URI and headers of
    /// `request`.
    #[must_use]
    pub fn unsigned(request: crate::Request) -> Self {
        let (http::request::Parts { uri, headers, .. }, _) = request.into_parts();
        Self { uri, headers, sign: None }
    }

    /// Returns the signer of a socket whose `security` is `requirements`: each handshake has the URI and headers of
    /// `request`, and a token source of `credentials` gives the credentials of `operation`, the handshake of the socket.
    #[must_use]
    pub fn signed<Op: Copy + Send + Sync + 'static>(
        request: crate::Request,
        credentials: Credentials<Op>,
        requirements: &'static [&'static [Requirement]],
        with: &'static [(&'static str, &'static str)],
        operation: Op,
    ) -> Self {
        let credentials = Arc::new(credentials);
        let sign: Sign = Box::new(move |mut request| {
            let credentials = Arc::clone(&credentials);
            Box::pin(async move {
                let resolved = resolve_auth(&credentials, requirements, with, operation).await?;
                apply_auth(&mut request, &resolved, requirements, with)?;
                Ok(request)
            })
        });
        Self { sign: Some(sign), ..Self::unsigned(request) }
    }

    /// Returns the request of the next handshake.
    async fn request(&self) -> Result<crate::Request, ClientError> {
        let mut request = crate::Request::default();
        *request.uri_mut() = self.uri.clone();
        *request.headers_mut() = self.headers.clone();
        match &self.sign {
            Some(sign) => sign(request).await,
            None => Ok(request),
        }
    }
}

/// A WebSocket that a generated client opened.
///
/// [`Session::recv`] reopens the socket, up to [`Session::max_retries`] times, when the peer closes it with any code but
/// `1000` or the connection breaks off, and then returns [`ClientError::Reconnected`] once. [`Session::request`] sends a
/// message and waits for its reply. What arrives meanwhile waits for [`Session::recv`]: once they pass the limit of one
/// message in all, the socket closes.
pub struct Session {
    transport: BoxTransport,
    signer: Arc<Signer>,
    max_message: usize,
    socket: Socket,
    /// The socket ended and does not open again.
    ended: bool,
    /// The attempts to open the socket again since the last message.
    attempted: u32,
    /// The attempts to open the socket again that a `recv` or `send` started: the socket and its attempt, or `None`
    /// once each failed.
    reopening: Option<Pending<'static, Option<(Socket, u32)>>>,
    /// The error that ended the socket that `reopening` replaces: `recv` returns it when no attempt opens one.
    failed: Option<ClientError>,
    /// [`ClientError::Reconnected`] when the socket opened again since the last `recv`.
    reconnected: Option<ClientError>,
    /// Messages that arrived while a request waited for its reply.
    queued: VecDeque<Message>,
    /// The bytes of `queued`: past `max_message` the socket closes.
    queued_bytes: usize,
    /// The time each pattern match of a decode may take: the one in force when the session opened.
    pattern_time: Option<Duration>,
    reconnect: Reconnect,
    keepalive: Keepalive,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").field("uri", &self.signer.uri).field("socket", &self.socket).finish_non_exhaustive()
    }
}

/// Opens a socket to `uri` through `transport` over HTTP/1.1: the request body carries the frames this end sends and the
/// response body brings the peer's. A transport that upgrades the connection after `101` puts its bytes there.
async fn open(transport: &BoxTransport, signer: &Signer, max_message: usize) -> Result<Socket, ClientError> {
    let (http::request::Parts { uri, headers, .. }, _) = signer.request().await?.into_parts();
    let (mut req, mut opening) = super::open(uri, http::Version::HTTP_11).map_err(ClientError::transport)?;
    req.headers_mut().extend(headers);
    if let Some(frames) = opening.frames() {
        *req.body_mut() = frames;
    }
    let resp = crate::client::transport::send_streaming(transport, req).await?;
    let (head, body) = resp.into_parts();
    // Clones share the stream: the body of a refused handshake is still there to read.
    let inbound = body.into_stream();
    match opening.finish(&head, inbound.clone(), max_message) {
        Ok((socket, _)) => Ok(socket),
        Err(RefusedError::Status(status)) => {
            let body = crate::Body::from(inbound).collect_within(max_message).await?;
            Err(ClientError::UnexpectedStatus { status, headers: head.headers, body })
        }
        Err(e @ RefusedError::Accept) => Err(ClientError::transport(e)),
    }
}

impl Session {
    /// Opens a socket through `transport` with the handshake of `signer`, which signs each reconnect again. A message
    /// longer than `max_message` bytes closes it with `1009`. Each pattern match of a decode takes at most the
    /// `max_pattern_time` in force here.
    ///
    /// # Errors
    /// The transport failed or the server did not accept the WebSocket.
    #[doc(hidden)]
    pub async fn open(transport: BoxTransport, signer: Signer, max_message: usize) -> Result<Self, ClientError> {
        let socket = open(&transport, &signer, max_message).await?;
        let reconnect = Reconnect { attempts: ATTEMPTS, retry: Duration::from_secs(1) };
        let queued = VecDeque::new();
        let pattern_time = crate::pattern_time::limit();
        Ok(Self {
            transport,
            signer: Arc::new(signer),
            max_message,
            socket,
            ended: false,
            attempted: 0,
            reopening: None,
            failed: None,
            reconnected: None,
            queued,
            queued_bytes: 0,
            pattern_time,
            reconnect,
            keepalive: Keepalive::default(),
        })
    }

    /// Ends the session after `n` attempts in a row to open the socket again fail. Without this it tries 5 times, the
    /// first after one second and each next one twice as late.
    #[must_use]
    pub const fn max_retries(mut self, n: u32) -> Self {
        self.reconnect.attempts = n;
        self
    }

    /// Ends the session where the socket closes. Do not reconnect.
    #[must_use]
    pub const fn no_reconnect(self) -> Self {
        self.max_retries(0)
    }

    /// Sets when the socket pings a quiet server, also once it opens again.
    pub const fn set_keepalive(&mut self, keepalive: Keepalive) {
        self.keepalive = keepalive;
        self.socket.set_keepalive(keepalive);
    }

    /// Opens the socket again after `close`, if the [`Reconnect`] allows. Returns whether it is open. The attempts of a
    /// `recv` or `send` that stopped early go on where they were.
    async fn reopen(&mut self, close: Option<&CloseFrame>) -> bool {
        if self.reopening.is_none() && (self.ended || !self.reconnect.allows(close)) {
            self.ended = true;
            return false;
        }
        let reopening = self.reopening.get_or_insert_with(|| {
            let (transport, signer) = (self.transport.clone(), Arc::clone(&self.signer));
            Box::pin(reopened(transport, signer, self.max_message, self.attempted, self.reconnect))
        });
        let opened = reopening.await;
        self.reopening = None;
        let Some((mut socket, attempt)) = opened else {
            self.ended = true;
            return false;
        };
        socket.set_keepalive(self.keepalive);
        self.socket = socket;
        self.attempted = attempt + 1;
        self.failed = None;
        self.reconnected = Some(ClientError::Reconnected(close.cloned()));
        true
    }

    /// Returns the next message, or `None` once the socket is closed for good.
    ///
    /// # Errors
    /// The peer broke the protocol or the connection failed, and the socket did not open again. Or the socket opened
    /// again: [`ClientError::Reconnected`], once, before the messages of the new connection.
    pub async fn recv(&mut self) -> Option<Result<Message, ClientError>> {
        if let Some(message) = self.queued.pop_front() {
            self.queued_bytes -= len(&message);
            return Some(Ok(message));
        }
        loop {
            if let Some(reconnected) = self.reconnected.take() {
                return Some(Err(reconnected));
            }
            if self.ended {
                return None;
            }
            match self.socket.recv().await {
                Some(Ok(message)) => {
                    self.attempted = 0;
                    return Some(Ok(message));
                }
                Some(Err(e)) => self.failed = Some(ClientError::transport(e)),
                None => {}
            }
            let close = self.socket.close_frame().cloned();
            if !self.reopen(close.as_ref()).await {
                return self.failed.take().map(Err);
            }
        }
    }

    /// Returns the next message decoded by `decode`.
    ///
    /// # Errors
    /// As [`Session::recv`], or the message is none that the channel declares.
    #[doc(hidden)]
    pub async fn recv_as<T>(&mut self, decode: fn(Message) -> Result<T, CloseFrame>) -> Option<Result<T, ClientError>> {
        let message = match self.recv().await? {
            Ok(message) => message,
            Err(e) => return Some(Err(e)),
        };
        Some(crate::pattern_time::within(self.pattern_time, || decode(message)).map_err(|close| ClientError::Decode {
            status: None,
            message: close.reason().to_owned(),
            body: bytes::Bytes::new(),
            pointer: String::new(),
        }))
    }

    /// Closes the socket with `frame` and waits for the peer's answer, at most 5 seconds. Messages that arrive meanwhile
    /// are dropped.
    ///
    /// # Errors
    /// The peer broke the protocol or the connection failed before it answered.
    pub async fn close(mut self, frame: CloseFrame) -> Result<(), ClientError> {
        self.socket.close(frame).await;
        while let Some(next) = self.socket.recv().await {
            next.map_err(ClientError::transport)?;
        }
        Ok(())
    }

    /// Polls [`Session::recv_as`] once. Each wait of it keeps where it is in the session, so a poll that starts it anew
    /// loses no message and no reconnect.
    #[doc(hidden)]
    pub fn poll_recv_as<T>(
        &mut self,
        cx: &mut Context<'_>,
        decode: fn(Message) -> Result<T, CloseFrame>,
    ) -> Poll<Option<Result<T, ClientError>>> {
        std::pin::pin!(self.recv_as(decode)).poll(cx)
    }

    /// Sends `message`, after opening the socket again if it closed and [`Session::max_retries`] allows.
    ///
    /// # Errors
    /// The socket is closed for good or the connection failed.
    pub async fn send(&mut self, message: Message) -> Result<(), ClientError> {
        if self.socket.send(message.clone()).await.is_ok() {
            return Ok(());
        }
        let close = self.socket.close_frame().cloned();
        if !self.reopen(close.as_ref()).await {
            return Err(ClientError::transport(super::SocketError::Closed));
        }
        self.socket.send(message).await.map_err(ClientError::transport)
    }

    /// Sends `request` as JSON and returns the first message after it that decodes as `R` and, when `asks_at` points
    /// at a value of the request, carries that value at `answers_at`: its correlation ID. Other messages wait for
    /// [`Session::recv`]. Once they pass `max_message` bytes in all, the socket closes with `1009`: none is lost.
    ///
    /// # Errors
    /// The request does not encode, the socket closed before the reply came, or the messages that arrived before it
    /// passed `max_message` bytes. A closed socket's error says its close code. A message that carries the
    /// correlation ID but decodes neither as `R` nor with `declared` is `ClientError::Decode`.
    #[doc(hidden)]
    pub async fn request<R: DeserializeOwned, M>(
        &mut self,
        request: &impl Serialize,
        asks_at: Option<&str>,
        answers_at: Option<&str>,
        declared: fn(Message) -> Result<M, CloseFrame>,
    ) -> Result<R, ClientError> {
        let request = serde_json::to_value(request).map_err(|e| ClientError::Encode(e.to_string()))?;
        let id = asks_at.and_then(|at| request.pointer(at)).cloned();
        self.send(Message::Text(request.to_string())).await?;
        loop {
            let message = match self.socket.recv().await {
                Some(Ok(message)) => {
                    self.attempted = 0;
                    message
                }
                Some(Err(e)) => return Err(ClientError::transport(e)),
                None => {
                    let reason = match self.socket.close_frame() {
                        Some(close) => format!("the WebSocket closed with {} before the reply came", close.code()),
                        None => "the WebSocket closed before the reply came".to_owned(),
                    };
                    return Err(ClientError::Transport(reason));
                }
            };
            if let Message::Text(text) = &message
                && let Ok(value) = serde_json::from_slice::<Value>(text.as_bytes())
                && id.as_ref().is_none_or(|id| answers_at.and_then(|at| value.pointer(at)) == Some(id))
            {
                match crate::pattern_time::within(self.pattern_time, || R::deserialize(&value)) {
                    Ok(reply) => return Ok(reply),
                    Err(e)
                        if id.is_some()
                            && crate::pattern_time::within(self.pattern_time, || declared(message.clone()))
                                .is_err() =>
                    {
                        let body = bytes::Bytes::copy_from_slice(text.as_bytes());
                        let message = e.to_string();
                        return Err(ClientError::Decode { status: None, message, body, pointer: String::new() });
                    }
                    Err(_) => {}
                }
            }
            self.queued_bytes += len(&message);
            self.queued.push_back(message);
            if self.queued_bytes > self.max_message {
                let reason = "the messages before the reply are longer than this endpoint accepts";
                self.socket.close(CloseFrame::new(CloseCode::TOO_BIG, reason)).await;
                return Err(ClientError::Transport(format!(
                    "{reason}: more than {} bytes came before the reply",
                    self.max_message
                )));
            }
        }
    }
}

/// Opens a socket through `transport` again, at most for the attempts from `from` that `reconnect` allows, each after
/// its wait: the socket and its attempt, or `None` once each failed.
async fn reopened(
    transport: BoxTransport,
    signer: Arc<Signer>,
    max_message: usize,
    from: u32,
    reconnect: Reconnect,
) -> Option<(Socket, u32)> {
    for attempt in from..reconnect.attempts {
        crate::transport::sleep(reconnect.retry.saturating_mul(1 << attempt.min(MAX_DOUBLINGS))).await;
        if let Ok(socket) = open(&transport, &signer, max_message).await {
            return Some((socket, attempt));
        }
    }
    None
}

/// Returns the bytes of the payload of `message`.
fn len(message: &Message) -> usize {
    match message {
        Message::Text(text) => text.len(),
        Message::Binary(data) => data.len(),
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use std::convert::Infallible;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::{Session, Signer};
    use crate::client::transport::BoxTransport;
    use crate::pattern_time::{limit, limited};
    use crate::websocket::{CloseCode, CloseFrame, Keepalive, Message};

    /// The updates that the server pushes.
    const UPDATES: usize = 10;
    /// The bytes of one update.
    const UPDATE: usize = 100;
    /// The limit of one message of the client: four updates and a half.
    const LIMIT: usize = 450;
    /// The limit of one message of the server, which no update reaches.
    const SERVER_LIMIT: usize = 1 << 16;
    /// How long the request may wait before the test fails.
    const PATIENCE: Duration = Duration::from_secs(5);

    /// A message with the correlation ID of the request is its reply: one that decodes neither as the reply nor as a
    /// message of the channel fails the request at once, rather than waiting for [`Session::recv`].
    #[test]
    fn a_reply_with_the_request_id_that_does_not_decode_fails_the_request() {
        #[derive(Debug, serde::Deserialize)]
        struct Connected {
            #[expect(dead_code, reason = "only its shape is decoded")]
            connect: serde_json::Map<String, serde_json::Value>,
        }
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(SERVER_LIMIT, Keepalive::never(), |mut socket| async move {
                    let _request = socket.recv().await;
                    let reply = r#"{"id":1,"connect":"not an object"}"#.to_owned();
                    let _sent = socket.send(Message::Text(reply)).await;
                    while socket.recv().await.is_some() {}
                }))
            });
            let request = http::Request::get("http://shop.example.com/stock").body(crate::Body::default()).unwrap();
            let mut session = Session::open(BoxTransport::new(server), Signer::unsigned(request), LIMIT).await.unwrap();
            let connect = serde_json::json!({"id": 1, "connect": {"token": "secret"}});
            let undeclared = |_| Err(CloseFrame::new(CloseCode::INTERNAL, "no message of the channel"));
            let reply = session.request::<Connected, ()>(&connect, Some("/id"), Some("/id"), undeclared);
            let deadline = crate::transport::sleep(PATIENCE);
            match futures_util::future::select(std::pin::pin!(reply), deadline).await {
                futures_util::future::Either::Left((reply, _)) => {
                    assert!(matches!(reply, Err(crate::ClientError::Decode { status: None, .. })), "{reply:?}");
                }
                futures_util::future::Either::Right(_) => panic!("the request still waits for its reply"),
            }
        });
    }

    /// A server that pushes ten updates of 100 bytes and never answers stops a request once they pass its limit: the
    /// request fails, the socket closes with `1009`, and every update still arrives.
    #[test]
    fn the_messages_before_a_reply_stop_at_the_limit_of_one_message() {
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(SERVER_LIMIT, Keepalive::never(), |mut socket| async move {
                    for _ in 0..UPDATES {
                        let _sent = socket.send(Message::Text("u".repeat(UPDATE))).await;
                    }
                    while socket.recv().await.is_some() {}
                }))
            });
            let request = http::Request::get("http://shop.example.com/orders").body(crate::Body::default()).unwrap();
            let signer = Signer::unsigned(request);
            let mut session = Session::open(BoxTransport::new(server), signer, LIMIT).await.unwrap().no_reconnect();
            let order = serde_json::json!({"id": 1});
            let request = session.request::<serde_json::Value, Message>(&order, Some("/id"), Some("/id"), Ok);
            let deadline = crate::transport::sleep(PATIENCE);
            let failed = match futures_util::future::select(std::pin::pin!(request), deadline).await {
                futures_util::future::Either::Left((failed, _)) => failed,
                futures_util::future::Either::Right(_) => panic!("the request waits for ever"),
            };
            assert!(failed.is_err(), "{failed:?}");
            assert_eq!(session.socket.close_frame().map(CloseFrame::code), None);
            let mut kept = 0;
            while let Some(Ok(_)) = session.recv().await {
                kept += 1;
            }
            assert_eq!(kept, UPDATES);
            assert_eq!(session.socket.close_frame().map(CloseFrame::code), Some(CloseCode::TOO_BIG));
        });
    }

    /// The pattern time of the server.
    const SERVER: Option<Duration> = Some(Duration::from_millis(10));
    /// The pattern time of the client.
    const CLIENT: Option<Duration> = Some(Duration::from_millis(20));
    /// The limit of one message on both ends.
    const BOTH_LIMIT: usize = 1 << 16;

    /// Each end decodes the messages of a socket within the pattern time in force when the socket opened, though they
    /// arrive after that.
    #[test]
    fn a_socket_decodes_within_the_pattern_time_of_its_opening() {
        crate::block_on(async {
            let seen = Arc::new(Mutex::new(None));
            let server = {
                let seen = Arc::clone(&seen);
                tower::service_fn(move |mut req: crate::Request| {
                    let seen = Arc::clone(&seen);
                    limited(SERVER, async move {
                        let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                            Ok(accepted) => accepted,
                            Err(refused) => return Ok::<_, Infallible>(refused),
                        };
                        Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), move |mut socket| async move {
                            *seen.lock().unwrap() = Some(limit());
                            let _sent = socket.send(Message::Text("restocked".to_owned())).await;
                            while socket.recv().await.is_some() {}
                        }))
                    })
                })
            };
            let request = http::Request::get("http://shop.example.com/stock").body(crate::Body::default()).unwrap();
            let signer = Signer::unsigned(request);
            let mut session =
                limited(CLIENT, Session::open(BoxTransport::new(server), signer, BOTH_LIMIT)).await.unwrap();
            let decoded = session.recv_as(|_| Ok(limit())).await.unwrap().unwrap();
            assert_eq!(decoded, CLIENT);
            assert_eq!(*seen.lock().unwrap(), Some(SERVER));
        });
    }

    /// The quiet time before the client pings, and its wait for an answer after.
    const QUIET: Duration = Duration::from_millis(100);

    /// A server that stays open but answers nothing, not even a ping, ends the client's socket by its keepalive.
    #[test]
    fn a_silent_server_ends_the_socket_by_its_keepalive() {
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), |socket| async move {
                    let _open = socket;
                    std::future::pending::<()>().await;
                }))
            });
            let request = http::Request::get("http://shop.example.com/stock").body(crate::Body::default()).unwrap();
            let signer = Signer::unsigned(request);
            let mut session =
                Session::open(BoxTransport::new(server), signer, BOTH_LIMIT).await.unwrap().no_reconnect();
            session.set_keepalive(Keepalive::new(QUIET, QUIET));
            let deadline = crate::transport::sleep(PATIENCE);
            let ended = match futures_util::future::select(std::pin::pin!(session.recv()), deadline).await {
                futures_util::future::Either::Left((ended, _)) => ended,
                futures_util::future::Either::Right(_) => panic!("the client waits for the silent server for ever"),
            };
            assert!(matches!(ended, Some(Err(_))), "{ended:?}");
        });
    }

    /// The attempts of [`Session::max_retries`] in the tests of reopening.
    const ATTEMPTS: u32 = 3;

    /// What a session saw of a server that closes each socket: the messages it received, the close code of each
    /// [`super::ClientError::Reconnected`] in order, and the handshakes that the server saw.
    type Seen = (usize, Vec<Option<CloseCode>>, u32);

    /// Returns what a session sees of a server that accepts each handshake and closes the socket with `1011`, after a
    /// message on the handshakes that `sends` picks. With `requests` the session receives through
    /// [`Session::request`], and the server waits for each request.
    fn reconnect_until_end(sends: fn(u32) -> bool, requests: bool) -> Result<Seen, String> {
        crate::block_on(async {
            let handshakes = Arc::new(AtomicU32::new(0));
            let server = {
                let handshakes = Arc::clone(&handshakes);
                tower::service_fn(move |mut req: crate::Request| {
                    let handshake = handshakes.fetch_add(1, Ordering::SeqCst);
                    async move {
                        let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                            Ok(accepted) => accepted,
                            Err(refused) => return Ok::<_, Infallible>(refused),
                        };
                        Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), move |mut socket| async move {
                            if requests {
                                let _request = socket.recv().await;
                            }
                            if sends(handshake) {
                                let _sent = socket.send(Message::Text(r#"{"sku":"A1"}"#.to_owned())).await;
                            }
                            socket.close(CloseFrame::new(CloseCode::INTERNAL, "restarting")).await;
                            while socket.recv().await.is_some() {}
                        }))
                    }
                })
            };
            let request = http::Request::get("http://shop.example.com/stock")
                .body(crate::Body::default())
                .map_err(|e| e.to_string())?;
            let signer = Signer::unsigned(request);
            let mut session = Session::open(BoxTransport::new(server), signer, BOTH_LIMIT)
                .await
                .map_err(|e| e.to_string())?
                .max_retries(ATTEMPTS);
            session.reconnect.retry = Duration::from_millis(1);
            let received = async {
                let mut received = 0;
                if requests {
                    while !session.ended {
                        received += usize::from(
                            session.request::<serde_json::Value, Message>(&(), None, None, Ok).await.is_ok(),
                        );
                    }
                }
                let mut reconnected = vec![];
                while let Some(item) = session.recv().await {
                    match item {
                        Ok(_) => received += 1,
                        Err(super::ClientError::Reconnected(close)) => reconnected.push(close.map(|c| c.code())),
                        Err(_) => break,
                    }
                }
                (received, reconnected)
            };
            let deadline = crate::transport::sleep(PATIENCE);
            match futures_util::future::select(std::pin::pin!(received), deadline).await {
                futures_util::future::Either::Left(((received, reconnected), _)) => {
                    Ok((received, reconnected, handshakes.load(Ordering::SeqCst)))
                }
                futures_util::future::Either::Right(_) => Err("the session reconnects for ever".to_owned()),
            }
        })
    }

    /// A server that closes each socket before any message ends the session after the attempts of one close.
    #[test]
    fn sockets_that_close_before_a_message_share_the_attempts() {
        let (received, _, handshakes) = reconnect_until_end(|_| false, false).unwrap();
        assert_eq!(received, 0);
        assert_eq!(handshakes, 1 + ATTEMPTS);
    }

    /// Each time the socket opens again, `recv` returns it once with the close code of the old socket: a client
    /// subscribes again there.
    #[test]
    fn each_reconnect_is_returned_once_with_its_close_code() {
        let (_, reconnected, handshakes) = reconnect_until_end(|handshake| handshake == 1, false).unwrap();
        assert_eq!(reconnected, vec![Some(CloseCode::INTERNAL); handshakes as usize - 1]);
    }

    /// A message gives back every attempt: after the message on the second handshake, the session tries again
    /// `ATTEMPTS` times.
    #[test]
    fn a_message_gives_back_the_attempts() {
        let (received, _, handshakes) = reconnect_until_end(|handshake| handshake == 1, false).unwrap();
        assert_eq!(received, 1);
        assert_eq!(handshakes, 2 + ATTEMPTS);
    }

    /// A reply to a request gives back every attempt too.
    #[test]
    fn a_reply_gives_back_the_attempts() {
        let (received, _, handshakes) = reconnect_until_end(|handshake| handshake == 1, true).unwrap();
        assert_eq!(received, 1);
        assert_eq!(handshakes, 2 + ATTEMPTS);
    }

    /// A client pings a quiet server unless told otherwise.
    #[test]
    fn a_client_pings_a_quiet_server_by_default() {
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), |mut socket| async move {
                    while socket.recv().await.is_some() {}
                }))
            });
            let request = http::Request::get("http://shop.example.com/stock").body(crate::Body::default()).unwrap();
            let session =
                Session::open(BoxTransport::new(server), Signer::unsigned(request), BOTH_LIMIT).await.unwrap();
            assert_ne!(session.keepalive, Keepalive::never());
        });
    }
}
