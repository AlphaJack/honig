//! The WebSocket of a generated client: opened through the client's transport, it waits for replies and reconnects.

use std::collections::VecDeque;
use std::fmt;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{CloseCode, CloseFrame, Keepalive, Message, RefusedError, Sender, Socket};
use crate::ClientError;
use crate::auth::Requirement;
use crate::client::auth::{Credentials, apply_auth, resolve_auth};
use crate::client::transport::BoxTransport;
use crate::transport::BoxFuture;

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
        self.attempts > 0 && close.is_none_or(|c| c.code() != CloseCode::NORMAL_CLOSURE)
    }
}

/// Signs a request of a handshake.
type Sign = Box<dyn Fn(crate::Request) -> BoxFuture<'static, Result<crate::Request, ClientError>> + Send + Sync>;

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
/// Its calls run at the same time: while [`Session::request`] waits for its reply, [`Session::recv`] returns what else
/// arrives and other messages go out. Whichever call waits reads the socket for all of them: a reply goes to the request
/// that waits for it, any other message to [`Session::recv`]. Once the messages that wait for [`Session::recv`] pass
/// the limit of one message in all, a request reads no further until [`Session::recv`] takes one.
///
/// [`Session::recv`] reopens the socket, up to [`Session::max_retries`] times, when the peer closes it with any code but
/// `1000` or the connection breaks off, and then returns [`ClientError::Reconnected`] once.
pub struct Session {
    transport: BoxTransport,
    signer: Arc<Signer>,
    max_message: usize,
    /// The time each pattern match of a decode may take: the one in force when the session opened.
    pattern_time: Option<Duration>,
    reconnect: Reconnect,
    keepalive: Keepalive,
    /// The call that locks it reads the next message for every call that waits.
    reader: futures_util::lock::Mutex<Reader>,
    shared: Mutex<Shared>,
}

/// The socket of a [`Session`] and what only the call that reads it touches.
struct Reader {
    socket: Socket,
    /// The attempts to open the socket again that a `recv` or `send` started: the socket and its attempt, or `None`
    /// once each failed.
    reopening: Option<BoxFuture<'static, Option<(Socket, u32)>>>,
    /// The error that ended the socket that `reopening` replaces: `recv` returns it when no attempt opens one.
    failed: Option<ClientError>,
}

/// Decides whether a message is the reply of a waiting request, and keeps it for the request when it is.
type Claim = Box<dyn FnMut(&Message) -> bool + Send>;

/// What the calls of a [`Session`] share besides its socket.
struct Shared {
    /// Sends on the socket that is open now.
    sender: Sender,
    /// Counts the ends of sockets: a request waits for its reply only while the socket it went out on is open.
    closed: u64,
    /// The socket ended and does not open again.
    ended: bool,
    /// The attempts to open the socket again since the last message.
    attempted: u32,
    /// [`ClientError::Reconnected`] when the socket opened again since the last `recv`.
    reconnected: Option<ClientError>,
    /// Messages that wait for [`Session::recv`].
    queued: VecDeque<Message>,
    /// The bytes of `queued`: past `max_message` a request waits for [`Session::recv`] before it reads.
    queued_bytes: usize,
    /// The requests that wait for their reply, by key.
    waiting: Vec<(u64, Claim)>,
    /// The key of the next request.
    next_key: u64,
    /// The calls to wake when any of this changes.
    wakers: Vec<Waker>,
}

impl Shared {
    /// Hands `message` to the request that it answers, or else returns it.
    fn claim(&mut self, message: Message) -> Option<Message> {
        self.attempted = 0;
        let claimed = self.waiting.iter_mut().any(|(_, claim)| claim(&message));
        self.wake();
        (!claimed).then_some(message)
    }

    /// Keeps `message` for [`Session::recv`].
    fn queue(&mut self, message: Message) {
        self.queued_bytes += len(&message);
        self.queued.push_back(message);
        self.wake();
    }

    /// Returns what [`Session::recv`] returns without reading the socket: a queued message, a reconnect, or the end.
    fn next(&mut self) -> Step<Option<Result<Message, ClientError>>> {
        if let Some(message) = self.queued.pop_front() {
            self.queued_bytes -= len(&message);
            self.wake();
            return Step::Done(Some(Ok(message)));
        }
        if let Some(reconnected) = self.reconnected.take() {
            return Step::Done(Some(Err(reconnected)));
        }
        if self.ended { Step::Done(None) } else { Step::Read }
    }

    /// Counts the end of the socket, so the requests that wait on it fail.
    fn close(&mut self) {
        self.closed += 1;
        self.wake();
    }

    fn wake(&mut self) {
        self.wakers.drain(..).for_each(Waker::wake);
    }
}

/// What a call does after it waited for its turn.
enum Step<T> {
    /// It returns `T`.
    Done(T),
    /// It waits for a change without reading the socket.
    Wait,
    /// It reads the socket.
    Read,
}

/// The turn of a call: its result, or the socket to read.
enum Turn<'a, T> {
    Done(T),
    Read(futures_util::lock::MutexGuard<'a, Reader>),
}

/// Takes a waiting request out of its [`Session`] once it returns or is dropped.
struct Waiting<'a> {
    session: &'a Session,
    key: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.session.shared().waiting.retain(|(key, _)| *key != self.key);
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").field("uri", &self.signer.uri).finish_non_exhaustive()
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
        let shared = Shared {
            sender: socket.sender(),
            closed: 0,
            ended: false,
            attempted: 0,
            reconnected: None,
            queued: VecDeque::new(),
            queued_bytes: 0,
            waiting: Vec::new(),
            next_key: 0,
            wakers: Vec::new(),
        };
        Ok(Self {
            transport,
            signer: Arc::new(signer),
            max_message,
            pattern_time: crate::pattern_time::limit(),
            reconnect: Reconnect { attempts: ATTEMPTS, retry: Duration::from_secs(1) },
            keepalive: Keepalive::default(),
            reader: futures_util::lock::Mutex::new(Reader { socket, reopening: None, failed: None }),
            shared: Mutex::new(shared),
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
    pub fn set_keepalive(&mut self, keepalive: Keepalive) {
        self.keepalive = keepalive;
        self.reader.get_mut().socket.set_keepalive(keepalive);
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `check` says the call is done, or until the call may read the socket and `check` says it should.
    async fn turn<T>(&self, mut check: impl FnMut(&mut Shared) -> Step<T>) -> Turn<'_, T> {
        let mut lock = None;
        poll_fn(|cx| {
            let mut shared = self.shared();
            let step = check(&mut shared);
            if !matches!(step, Step::Done(_)) {
                crate::waker::register_among(&mut shared.wakers, cx);
            }
            drop(shared);
            match step {
                Step::Done(done) => Poll::Ready(Turn::Done(done)),
                Step::Wait => {
                    // Dropped, a lock that was handed to it goes on to the next call that waits.
                    lock = None;
                    Poll::Pending
                }
                Step::Read => Pin::new(lock.get_or_insert_with(|| self.reader.lock())).poll(cx).map(Turn::Read),
            }
        })
        .await
    }

    /// Opens the socket again after `close`, if the [`Reconnect`] allows. Returns whether it is open. The attempts of a
    /// `recv` or `send` that stopped early go on where they were.
    async fn reopen(&self, reader: &mut Reader, close: Option<&CloseFrame>) -> bool {
        let attempted = {
            let mut shared = self.shared();
            shared.close();
            if reader.reopening.is_none() && (shared.ended || !self.reconnect.allows(close)) {
                shared.ended = true;
                return false;
            }
            shared.attempted
        };
        let reopening = reader.reopening.get_or_insert_with(|| {
            let (transport, signer) = (self.transport.clone(), Arc::clone(&self.signer));
            Box::pin(reopened(transport, signer, self.max_message, attempted, self.reconnect))
        });
        let opened = reopening.await;
        reader.reopening = None;
        let mut shared = self.shared();
        let Some((mut socket, attempt)) = opened else {
            shared.ended = true;
            shared.wake();
            return false;
        };
        socket.set_keepalive(self.keepalive);
        shared.sender = socket.sender();
        shared.attempted = attempt + 1;
        shared.reconnected = Some(ClientError::Reconnected(close.cloned()));
        // A request sent on the old socket while it reopened gets no reply.
        shared.close();
        reader.socket = socket;
        reader.failed = None;
        true
    }

    /// Returns the next message, or `None` once the socket is closed for good.
    ///
    /// # Errors
    /// The peer broke the protocol or the connection failed, and the socket did not open again. Or the socket opened
    /// again: [`ClientError::Reconnected`], once, before the messages of the new connection.
    pub async fn recv(&self) -> Option<Result<Message, ClientError>> {
        let mut reader = match self.turn(Shared::next).await {
            Turn::Done(next) => return next,
            Turn::Read(reader) => reader,
        };
        loop {
            let next = self.shared().next();
            if let Step::Done(next) = next {
                return next;
            }
            match reader.socket.recv().await {
                Some(Ok(message)) => {
                    let unclaimed = self.shared().claim(message);
                    match unclaimed {
                        Some(message) => return Some(Ok(message)),
                        None => continue,
                    }
                }
                Some(Err(e)) => reader.failed = Some(ClientError::transport(e)),
                None => {}
            }
            let close = reader.socket.close_frame().cloned();
            if !self.reopen(&mut reader, close.as_ref()).await {
                return reader.failed.take().map(Err);
            }
        }
    }

    /// Returns the next message decoded by `decode`.
    ///
    /// # Errors
    /// As [`Session::recv`], or the message is none that the channel declares.
    #[doc(hidden)]
    pub async fn recv_as<T>(&self, decode: fn(Message) -> Result<T, CloseFrame>) -> Option<Result<T, ClientError>> {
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
    pub async fn close(self, frame: CloseFrame) -> Result<(), ClientError> {
        let mut reader = self.reader.into_inner();
        reader.socket.close(frame).await;
        while let Some(next) = reader.socket.recv().await {
            next.map_err(ClientError::transport)?;
        }
        Ok(())
    }

    /// Polls [`Session::recv_as`] once. Each wait of it keeps where it is in the session, so a poll that starts it anew
    /// loses no message and no reconnect.
    #[doc(hidden)]
    pub fn poll_recv_as<T>(
        &self,
        cx: &mut Context<'_>,
        decode: fn(Message) -> Result<T, CloseFrame>,
    ) -> Poll<Option<Result<T, ClientError>>> {
        std::pin::pin!(self.recv_as(decode)).poll(cx)
    }

    /// Sends `message`, after opening the socket again if it closed and [`Session::max_retries`] allows.
    ///
    /// # Errors
    /// The socket is closed for good or the connection failed.
    pub async fn send(&self, message: Message) -> Result<(), ClientError> {
        self.send_on(message).await.map(drop)
    }

    /// Sends `message` as [`Session::send`] does, and returns the count of socket ends when it went out.
    async fn send_on(&self, message: Message) -> Result<u64, ClientError> {
        let current = || {
            let shared = self.shared();
            (shared.sender.clone(), shared.closed)
        };
        let (sender, closed) = current();
        if sender.send(message.clone()).await.is_ok() {
            return Ok(closed);
        }
        let mut reader = self.reader.lock().await;
        // Another call may have opened the socket again meanwhile.
        let (sender, closed) = current();
        if sender.send(message.clone()).await.is_ok() {
            return Ok(closed);
        }
        let close = reader.socket.close_frame().cloned();
        if !self.reopen(&mut reader, close.as_ref()).await {
            return Err(ClientError::transport(super::SocketError::Closed));
        }
        drop(reader);
        let (sender, closed) = current();
        sender.send(message).await.map_err(ClientError::transport)?;
        Ok(closed)
    }

    /// Sends `request` as JSON and returns the first message after it that decodes as `R` and, when `asks_at` points
    /// at a value of the request, carries that value at `answers_at`: its correlation ID. Other messages wait for
    /// [`Session::recv`]: once they pass `max_message` bytes in all, the request reads no further until
    /// [`Session::recv`] takes one.
    ///
    /// # Errors
    /// The request does not encode, or the socket closed before the reply came. A closed socket's error says its close
    /// code. A message that carries the correlation ID but decodes neither as `R` nor with `declared` is
    /// `ClientError::Decode`.
    #[doc(hidden)]
    pub async fn request<R: DeserializeOwned + Send + 'static, M: 'static>(
        &self,
        request: &impl Serialize,
        asks_at: Option<&str>,
        answers_at: Option<&str>,
        declared: fn(Message) -> Result<M, CloseFrame>,
    ) -> Result<R, ClientError> {
        let request = crate::error::to_value(request)?;
        let id = asks_at.and_then(|at| request.pointer(at)).cloned();
        let reply = Arc::new(Mutex::new(None));
        let claim: Claim = {
            let (reply, answers_at, pattern_time) =
                (Arc::clone(&reply), answers_at.map(str::to_owned), self.pattern_time);
            Box::new(move |message| {
                let mut reply = reply.lock().unwrap_or_else(PoisonError::into_inner);
                if reply.is_some() {
                    return false;
                }
                *reply = answer(message, id.as_ref(), answers_at.as_deref(), declared, pattern_time);
                reply.is_some()
            })
        };
        let _waiting = {
            let mut shared = self.shared();
            let key = shared.next_key;
            shared.next_key += 1;
            shared.waiting.push((key, claim));
            Waiting { session: self, key }
        };
        let sent = self.send_on(Message::Text(request.to_string())).await?;
        let check = |shared: &mut Shared| {
            let taken = reply.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(reply) = taken {
                return Step::Done(reply);
            }
            if shared.closed != sent || shared.ended {
                return Step::Done(Err(ClientError::Transport(
                    "the WebSocket closed before the reply came".to_owned(),
                )));
            }
            if shared.queued_bytes > self.max_message { Step::Wait } else { Step::Read }
        };
        loop {
            let mut reader = match self.turn(check).await {
                Turn::Done(reply) => return reply,
                Turn::Read(reader) => reader,
            };
            let step = check(&mut self.shared());
            match step {
                Step::Done(reply) => return reply,
                Step::Wait => continue,
                Step::Read => {}
            }
            match reader.socket.recv().await {
                Some(Ok(message)) => {
                    let mut shared = self.shared();
                    if let Some(message) = shared.claim(message) {
                        shared.queue(message);
                    }
                }
                Some(Err(e)) => {
                    self.shared().close();
                    return Err(ClientError::transport(e));
                }
                None => {
                    self.shared().close();
                    let reason = match reader.socket.close_frame() {
                        Some(close) => format!("the WebSocket closed with {} before the reply came", close.code()),
                        None => "the WebSocket closed before the reply came".to_owned(),
                    };
                    return Err(ClientError::Transport(reason));
                }
            }
        }
    }
}

/// Returns the reply in `message` of a request that carries `id`: `message` carries `id` at `answers_at` and decodes as
/// `R`, or without `id` it decodes as `R`. A message that carries `id` but decodes neither as `R` nor with `declared` is
/// an error.
fn answer<R: DeserializeOwned, M>(
    message: &Message,
    id: Option<&Value>,
    answers_at: Option<&str>,
    declared: fn(Message) -> Result<M, CloseFrame>,
    pattern_time: Option<Duration>,
) -> Option<Result<R, ClientError>> {
    let Message::Text(text) = message else { return None };
    let value = crate::json::from_slice::<Value>(text.as_bytes()).ok()?;
    if id.is_some_and(|id| answers_at.and_then(|at| value.pointer(at)) != Some(id)) {
        return None;
    }
    match crate::pattern_time::within(pattern_time, || R::deserialize(&value)) {
        Ok(reply) => Some(Ok(reply)),
        Err(e) if id.is_some() && crate::pattern_time::within(pattern_time, || declared(message.clone())).is_err() => {
            let body = bytes::Bytes::copy_from_slice(text.as_bytes());
            Some(Err(ClientError::Decode { status: None, message: e.to_string(), body, pointer: String::new() }))
        }
        Err(_) => None,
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
            let session = Session::open(BoxTransport::new(server), Signer::unsigned(request), LIMIT).await.unwrap();
            let connect = serde_json::json!({"id": 1, "connect": {"token": "secret"}});
            let undeclared = |_| Err(CloseFrame::new(CloseCode::INTERNAL_ERROR, "no message of the channel"));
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

    /// A request with a number that JSON cannot write fails before it is sent, as a JSON body does.
    #[test]
    fn a_request_with_a_number_that_json_cannot_write_is_not_sent() {
        #[derive(serde::Serialize)]
        struct Quote {
            id: u32,
            price: f64,
        }
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(SERVER_LIMIT, Keepalive::never(), |mut socket| async move {
                    while socket.recv().await.is_some() {}
                }))
            });
            let request = http::Request::get("http://shop.example.com/stock").body(crate::Body::default()).unwrap();
            let session = Session::open(BoxTransport::new(server), Signer::unsigned(request), LIMIT).await.unwrap();
            let quote = Quote { id: 1, price: f64::NAN };
            let undeclared = |_| Err(CloseFrame::new(CloseCode::INTERNAL_ERROR, "no message of the channel"));
            let reply = session.request::<serde_json::Value, ()>(&quote, Some("/id"), Some("/id"), undeclared);
            let deadline = crate::transport::sleep(PATIENCE);
            match futures_util::future::select(std::pin::pin!(reply), deadline).await {
                futures_util::future::Either::Left((reply, _)) => {
                    assert!(matches!(reply, Err(crate::ClientError::Encode(_))), "{reply:?}");
                }
                futures_util::future::Either::Right(_) => panic!("the request was sent and waits for its reply"),
            }
        });
    }

    /// A server that pushes ten updates of 100 bytes before the reply of a request: the request gets its reply while
    /// `recv` takes every update, though together they pass the limit of one message.
    #[test]
    fn a_request_gets_its_reply_while_recv_takes_the_messages_before_it() {
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(SERVER_LIMIT, Keepalive::never(), |mut socket| async move {
                    let _request = socket.recv().await;
                    for _ in 0..UPDATES {
                        let _sent = socket.send(Message::Text("u".repeat(UPDATE))).await;
                    }
                    let _sent = socket.send(Message::Text(r#"{"id":1}"#.to_owned())).await;
                    while socket.recv().await.is_some() {}
                }))
            });
            let request = http::Request::get("http://shop.example.com/orders").body(crate::Body::default()).unwrap();
            let signer = Signer::unsigned(request);
            let session = Session::open(BoxTransport::new(server), signer, LIMIT).await.unwrap().no_reconnect();
            let order = serde_json::json!({"id": 1});
            let reply = session.request::<serde_json::Value, Message>(&order, Some("/id"), Some("/id"), Ok);
            let updates = async {
                let mut kept = 0;
                while kept < UPDATES {
                    match session.recv().await {
                        Some(Ok(_)) => kept += 1,
                        other => panic!("{other:?}"),
                    }
                }
                kept
            };
            let both = futures_util::future::join(reply, updates);
            let deadline = crate::transport::sleep(PATIENCE);
            let (reply, kept) = match futures_util::future::select(std::pin::pin!(both), deadline).await {
                futures_util::future::Either::Left((both, _)) => both,
                futures_util::future::Either::Right(_) => panic!("the request or recv waits for ever"),
            };
            assert_eq!(reply.unwrap(), serde_json::json!({"id": 1}));
            assert_eq!(kept, UPDATES);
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
            let session = limited(CLIENT, Session::open(BoxTransport::new(server), signer, BOTH_LIMIT)).await.unwrap();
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
    /// The wait before the first attempt in the tests of reopening.
    const RETRY: Duration = Duration::from_millis(1);

    /// What a session saw of a server that closes each socket: the messages it received, the close code of each
    /// [`super::ClientError::Reconnected`] in order, and the handshakes that the server saw.
    type Seen = (usize, Vec<Option<CloseCode>>, u32);

    /// Returns what a session that waits `retry` before it reopens sees of a server that accepts each handshake and
    /// closes the socket with `code`, after a message on the handshakes that `sends` picks. With `requests` the session
    /// receives through [`Session::request`], and the server waits for each request.
    fn reconnect_until_end(
        sends: fn(u32) -> bool,
        requests: bool,
        code: CloseCode,
        retry: Duration,
    ) -> Result<Seen, String> {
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
                            socket.close(CloseFrame::new(code, "restarting")).await;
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
            session.reconnect.retry = retry;
            let received = async {
                let mut received = 0;
                if requests {
                    while !session.shared().ended {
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
        let (received, _, handshakes) =
            reconnect_until_end(|_| false, false, CloseCode::INTERNAL_ERROR, RETRY).unwrap();
        assert_eq!(received, 0);
        assert_eq!(handshakes, 1 + ATTEMPTS);
    }

    /// Each time the socket opens again, `recv` returns it once with the close code of the old socket: a client
    /// subscribes again there.
    #[test]
    fn each_reconnect_is_returned_once_with_its_close_code() {
        let (_, reconnected, handshakes) =
            reconnect_until_end(|handshake| handshake == 1, false, CloseCode::INTERNAL_ERROR, RETRY).unwrap();
        assert_eq!(reconnected, vec![Some(CloseCode::INTERNAL_ERROR); handshakes as usize - 1]);
    }

    /// A message gives back every attempt: after the message on the second handshake, the session tries again
    /// `ATTEMPTS` times.
    #[test]
    fn a_message_gives_back_the_attempts() {
        let (received, _, handshakes) =
            reconnect_until_end(|handshake| handshake == 1, false, CloseCode::INTERNAL_ERROR, RETRY).unwrap();
        assert_eq!(received, 1);
        assert_eq!(handshakes, 2 + ATTEMPTS);
    }

    /// A reply to a request gives back every attempt too.
    #[test]
    fn a_reply_gives_back_the_attempts() {
        let (received, _, handshakes) =
            reconnect_until_end(|handshake| handshake == 1, true, CloseCode::INTERNAL_ERROR, RETRY).unwrap();
        assert_eq!(received, 1);
        assert_eq!(handshakes, 2 + ATTEMPTS);
    }

    /// A socket that the server closes with `1000` ends the session: it does not open again.
    #[test]
    fn a_normal_close_ends_the_session() {
        let (received, reconnected, handshakes) =
            reconnect_until_end(|_| false, false, CloseCode::NORMAL_CLOSURE, RETRY).unwrap();
        assert_eq!((received, reconnected, handshakes), (0, vec![], 1));
    }

    /// The wait before each attempt is twice the one before.
    #[test]
    fn each_attempt_waits_twice_as_long() {
        const FIRST: Duration = Duration::from_millis(20);
        let started = std::time::Instant::now();
        let (_, _, handshakes) = reconnect_until_end(|_| false, false, CloseCode::INTERNAL_ERROR, FIRST).unwrap();
        assert_eq!(handshakes, 1 + ATTEMPTS);
        assert!(started.elapsed() >= FIRST * 7, "{:?}", started.elapsed());
    }

    /// Counts the wakes of a future that a test polls by hand.
    #[derive(Default)]
    struct Wakes(AtomicU32);

    impl std::task::Wake for Wakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Polls `future` until it is ready, or pending with no wake left to answer: its output when ready.
    fn settle<F: Future + Unpin>(future: &mut F, wakes: &Arc<Wakes>) -> Option<F::Output> {
        let waker = std::task::Waker::from(Arc::clone(wakes));
        let mut cx = std::task::Context::from_waker(&waker);
        loop {
            let before = wakes.0.load(Ordering::SeqCst);
            if let std::task::Poll::Ready(output) = std::pin::Pin::new(&mut *future).poll(&mut cx) {
                return Some(output);
            }
            if wakes.0.load(Ordering::SeqCst) == before {
                return None;
            }
        }
    }

    /// A request reads until the updates that wait for `recv` pass the limit of one message, and reads on, woken, each
    /// time `recv` takes one: it gets its reply once `recv` took enough.
    #[test]
    fn a_request_reads_on_as_recv_takes_the_messages_before_it() {
        const LIMIT: usize = 5 * UPDATE;
        let server = tower::service_fn(|mut req: crate::Request| async move {
            let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                Ok(accepted) => accepted,
                Err(refused) => return Ok::<_, Infallible>(refused),
            };
            Ok(accepted.open(SERVER_LIMIT, Keepalive::never(), |mut socket| async move {
                let _request = socket.recv().await;
                for _ in 0..UPDATES {
                    let _sent = socket.send(Message::Text("u".repeat(UPDATE))).await;
                }
                let _sent = socket.send(Message::Text(r#"{"id":1}"#.to_owned())).await;
                while socket.recv().await.is_some() {}
            }))
        });
        let request = http::Request::get("http://shop.example.com/orders").body(crate::Body::default()).unwrap();
        let session = crate::block_on(Session::open(BoxTransport::new(server), Signer::unsigned(request), LIMIT))
            .unwrap()
            .no_reconnect();
        let order = serde_json::json!({"id": 1});
        let mut reply = Box::pin(session.request::<serde_json::Value, Message>(&order, Some("/id"), Some("/id"), Ok));
        let wakes = Arc::new(Wakes::default());
        // Six updates of 100 bytes pass the limit of 500. Each update that `recv` takes lets the request read one
        // more, and after the tenth the reply.
        assert!(settle(&mut reply, &wakes).is_none(), "the request read past the limit");
        for taken in 1..=5 {
            let before = wakes.0.load(Ordering::SeqCst);
            assert!(matches!(crate::block_on(session.recv()), Some(Ok(_))));
            assert!(wakes.0.load(Ordering::SeqCst) > before, "the request is not woken after update {taken}");
            let replied = settle(&mut reply, &wakes);
            match taken {
                5 => assert_eq!(replied.unwrap().unwrap(), serde_json::json!({"id": 1})),
                _ => assert!(replied.is_none(), "the request read past the limit after update {taken}"),
            }
        }
    }

    /// A request fails once the socket it went out on closes, also when `recv` read the close and opened another.
    #[test]
    fn a_request_fails_when_recv_reopens_its_socket() {
        let handshakes = Arc::new(AtomicU32::new(0));
        let server = tower::service_fn(move |mut req: crate::Request| {
            let handshake = handshakes.fetch_add(1, Ordering::SeqCst);
            async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), move |mut socket| async move {
                    if handshake == 0 {
                        let _request = socket.recv().await;
                        socket.close(CloseFrame::new(CloseCode::INTERNAL_ERROR, "restarting")).await;
                    }
                    while socket.recv().await.is_some() {}
                }))
            }
        });
        crate::block_on(async {
            let request = http::Request::get("http://shop.example.com/orders").body(crate::Body::default()).unwrap();
            let mut session =
                Session::open(BoxTransport::new(server), Signer::unsigned(request), BOTH_LIMIT).await.unwrap();
            session.reconnect.retry = RETRY;
            let order = serde_json::json!({"id": 1});
            let reply = session.request::<serde_json::Value, Message>(&order, Some("/id"), Some("/id"), Ok);
            let both = futures_util::future::join(session.recv(), reply);
            let deadline = crate::transport::sleep(PATIENCE);
            let (reconnected, reply) = match futures_util::future::select(std::pin::pin!(both), deadline).await {
                futures_util::future::Either::Left((both, _)) => both,
                futures_util::future::Either::Right(_) => panic!("the request waits on the new socket"),
            };
            assert!(matches!(reconnected, Some(Err(super::ClientError::Reconnected(Some(_))))), "{reconnected:?}");
            assert!(matches!(reply, Err(super::ClientError::Transport(_))), "{reply:?}");
        });
    }

    /// A message sent after the socket closed opens it again and goes out on the new socket.
    #[test]
    fn a_send_after_a_close_goes_out_on_a_new_socket() {
        let handshakes = Arc::new(AtomicU32::new(0));
        let server = tower::service_fn(move |mut req: crate::Request| {
            let handshake = handshakes.fetch_add(1, Ordering::SeqCst);
            async move {
                let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, Infallible>(refused),
                };
                Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), move |mut socket| async move {
                    let received = socket.recv().await;
                    if handshake == 0 {
                        socket.close(CloseFrame::new(CloseCode::INTERNAL_ERROR, "restarting")).await;
                    } else if let Some(Ok(Message::Text(text))) = received {
                        let _sent = socket.send(Message::Text(format!("got {text}"))).await;
                    }
                    while socket.recv().await.is_some() {}
                }))
            }
        });
        crate::block_on(async {
            let request = http::Request::get("http://shop.example.com/stock").body(crate::Body::default()).unwrap();
            let mut session =
                Session::open(BoxTransport::new(server), Signer::unsigned(request), BOTH_LIMIT).await.unwrap();
            session.reconnect.retry = RETRY;
            let order = serde_json::json!({"sku": "A1"});
            let refused = session.request::<serde_json::Value, Message>(&order, None, None, Ok).await;
            assert!(refused.is_err(), "{refused:?}");
            session.send(Message::Text("restock A1".to_owned())).await.unwrap();
            assert!(matches!(session.recv().await, Some(Err(super::ClientError::Reconnected(_)))));
            assert_eq!(session.recv().await.unwrap().unwrap(), Message::Text("got restock A1".to_owned()));
        });
    }

    /// A request that gets its reply leaves the other requests waiting for theirs.
    #[test]
    fn a_reply_leaves_the_other_requests_waiting() {
        let server = tower::service_fn(|mut req: crate::Request| async move {
            let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                Ok(accepted) => accepted,
                Err(refused) => return Ok::<_, Infallible>(refused),
            };
            Ok(accepted.open(BOTH_LIMIT, Keepalive::never(), |mut socket| async move {
                let _requests = (socket.recv().await, socket.recv().await);
                let _sent = socket.send(Message::Text(r#"{"id":1}"#.to_owned())).await;
                let _next = socket.recv().await;
                let _sent = socket.send(Message::Text(r#"{"id":2}"#.to_owned())).await;
                while socket.recv().await.is_some() {}
            }))
        });
        crate::block_on(async {
            let request = http::Request::get("http://shop.example.com/orders").body(crate::Body::default()).unwrap();
            let session =
                Session::open(BoxTransport::new(server), Signer::unsigned(request), BOTH_LIMIT).await.unwrap();
            let (first, second) = (serde_json::json!({"id": 1}), serde_json::json!({"id": 2}));
            let second = session.request::<serde_json::Value, Message>(&second, Some("/id"), Some("/id"), Ok);
            let first = async {
                let reply = session.request::<serde_json::Value, Message>(&first, Some("/id"), Some("/id"), Ok).await;
                session.send(Message::Text("next".to_owned())).await.unwrap();
                reply
            };
            let both = futures_util::future::join(second, first);
            let deadline = crate::transport::sleep(PATIENCE);
            let (second, first) = match futures_util::future::select(std::pin::pin!(both), deadline).await {
                futures_util::future::Either::Left((both, _)) => both,
                futures_util::future::Either::Right(_) => panic!("a request waits for ever"),
            };
            assert_eq!(first.unwrap(), serde_json::json!({"id": 1}));
            assert_eq!(second.unwrap(), serde_json::json!({"id": 2}));
        });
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
