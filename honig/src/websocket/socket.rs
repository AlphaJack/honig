//! The socket that a session reads and writes, and the body that carries its frames out.

use std::fmt;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;

use super::decoder::{Decoder, Event, Violation};
use super::frame::{MASK_LEN, Opcode, encode, encoded_len};
use super::{CloseCode, CloseFrame};
#[cfg(feature = "server")]
use crate::MaybeSend;
use crate::source::BodySource;
#[cfg(feature = "server")]
use crate::source::drive;
use crate::transport::Role;
use crate::waker::register;
use crate::{BoxFuture, ByteStream, ClientError};

/// The bytes after an upgrade, which [`handoff`](super::hyper::handoff) puts beside the body of the request:
/// the body stays the HTTP body, so a route that opens no socket reads and answers it as usual.
#[cfg(feature = "hyper")]
#[derive(Debug, Clone)]
pub(crate) struct AfterUpgrade(pub(crate) ByteStream);

/// How many bytes of frames wait for the peer before [`Socket::send`] waits too.
const BACKLOG: usize = 64 * 1024;

/// A whole message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Text, always UTF-8.
    Text(String),
    /// Bytes.
    Binary(Bytes),
}

/// Why a socket stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketError {
    /// The peer broke the protocol. The socket sent a close frame with this code and reason.
    Protocol(CloseCode, &'static str),
    /// The connection under the socket failed.
    Transport(String),
    /// The socket is closed: no more messages go out.
    Closed,
}

impl fmt::Display for SocketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(code, reason) => write!(f, "the peer broke the WebSocket protocol ({code}): {reason}"),
            Self::Transport(e) => write!(f, "the connection failed: {e}"),
            Self::Closed => f.write_str("the WebSocket is closed"),
        }
    }
}

impl std::error::Error for SocketError {}

/// When a socket pings a peer that sent nothing, which tells a quiet peer from one that vanished without closing the
/// connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keepalive {
    /// The silence of the peer before a ping, then the silence after it before the socket gives up.
    pings: Option<(Duration, Duration)>,
}

/// The silence of the peer before a ping of [`Keepalive::default`]: under the idle timeout of a minute of many proxies.
const PING_AFTER: Duration = Duration::from_secs(20);
/// How long a peer has to answer a ping of [`Keepalive::default`].
const PONG_WAIT: Duration = Duration::from_secs(20);

impl Default for Keepalive {
    /// Pings a peer that sent nothing for 20 seconds, and ends the socket when it then sends nothing for 20 more.
    fn default() -> Self {
        Self::new(PING_AFTER, PONG_WAIT)
    }
}

impl Keepalive {
    /// Pings the peer once it sent nothing for a whole `interval`. A peer that then sends nothing for `deadline`, not
    /// even the pong, ends the socket with [`SocketError::Transport`].
    #[must_use]
    pub const fn new(interval: Duration, deadline: Duration) -> Self {
        Self { pings: Some((interval, deadline)) }
    }

    /// Sends no ping: a peer that vanishes is noticed only by the timeouts of the transport.
    #[must_use]
    pub const fn never() -> Self {
        Self { pings: None }
    }

    /// Returns how long the socket waits for the peer: until a ping, or after one once `pinged`.
    fn wait(self, pinged: bool) -> Option<Duration> {
        self.pings.map(|(interval, deadline)| if pinged { deadline } else { interval })
    }
}

/// How many masking keys one fetch of randomness gives.
const KEYS_PER_FETCH: usize = 64;

/// Where masking keys of a client come from: OS randomness, fetched for many frames at once (RFC 6455 section 10.3).
#[derive(Default)]
struct Masks {
    pool: Vec<u8>,
}

impl Masks {
    fn next(&mut self) -> Result<[u8; MASK_LEN], SocketError> {
        if self.pool.len() < MASK_LEN {
            self.pool = vec![0; KEYS_PER_FETCH * MASK_LEN];
            getrandom::fill(&mut self.pool).map_err(|e| SocketError::Transport(e.to_string()))?;
        }
        let key = self.pool.split_off(self.pool.len() - MASK_LEN);
        key.try_into().map_err(|_not_four_bytes| SocketError::Transport("a masking key is 4 bytes".to_owned()))
    }
}

/// Returns the key that masks the next frame of a client: `None` for a server, whose frames go unmasked.
fn next_mask(masks: &mut Option<Masks>) -> Result<Option<[u8; MASK_LEN]>, SocketError> {
    masks.as_mut().map(Masks::next).transpose()
}

/// Sends messages on a [`Socket`] from outside the loop that receives: from [`Socket::sender`].
///
/// Each clone queues its frames behind those of the socket. Once the socket is closed every send fails.
pub struct Sender {
    out: Writer,
    masks: Option<Mutex<Masks>>,
}

impl Sender {
    /// Returns a sender into `out`. `masked`: it sends as a client, each frame masked.
    pub(crate) fn new(out: Writer, masked: bool) -> Self {
        Self { out, masks: masked.then(Mutex::default) }
    }

    /// Returns the key that masks the next frame: `None` for a server, whose frames go unmasked.
    fn mask(&self) -> Result<Option<[u8; MASK_LEN]>, SocketError> {
        self.masks.as_ref().map(|masks| masks.lock().unwrap_or_else(PoisonError::into_inner).next()).transpose()
    }

    /// Sends one message as one frame.
    ///
    /// # Errors
    /// The socket is closed.
    pub async fn send(&self, message: Message) -> Result<(), SocketError> {
        let mask = self.mask()?;
        let (opcode, payload): (Opcode, &[u8]) = match &message {
            Message::Text(text) => (Opcode::Text, text.as_bytes()),
            Message::Binary(data) => (Opcode::Binary, data),
        };
        self.out.frame(true, opcode, payload, mask).await
    }

    /// Returns whether every send fails: the connection ended, or a close frame went out.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.out.is_closed()
    }

    /// Starts the closing handshake with `frame`: the socket then receives until the peer answers, and every send
    /// fails. A socket that already sent its close frame sends no other.
    ///
    /// # Errors
    /// The connection is gone.
    pub async fn close(&self, frame: CloseFrame) -> Result<(), SocketError> {
        closing(&frame);
        let mask = self.mask()?;
        self.out.frame(true, Opcode::Close, &close_payload(&frame), mask).await
    }
}

/// Records that this end closes its socket with `frame`.
fn closing(frame: &CloseFrame) {
    let (code, reason) = (frame.code().as_u16(), frame.reason());
    tracing::info!(websocket.close.code = code, websocket.close.reason = reason, "this end closes the WebSocket");
}

/// Returns the payload of a close frame: its code, then its reason (section 5.5.1).
fn close_payload(frame: &CloseFrame) -> Vec<u8> {
    let mut payload = frame.code().as_u16().to_be_bytes().to_vec();
    payload.extend_from_slice(frame.reason().as_bytes());
    payload
}

impl Clone for Sender {
    fn clone(&self) -> Self {
        Self::new(self.out.clone(), self.masks.is_some())
    }
}

impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender").finish_non_exhaustive()
    }
}

/// One end of a WebSocket: it receives the peer's messages and sends its own.
///
/// Pings are answered as they arrive and the closing handshake is done for you: [`Socket::recv`] returns `None` once
/// it is over. While [`Socket::recv`] waits, the socket pings a quiet peer by its [`Keepalive`].
pub struct Socket {
    inbound: ByteStream,
    decoder: Decoder,
    out: Writer,
    masks: Option<Masks>,
    done: bool,
    /// The close frame of the peer.
    closed: Option<CloseFrame>,
    /// The deadline of the peer's close frame, once this end sent its own.
    closing: Option<BoxFuture<'static, ()>>,
    keepalive: Keepalive,
    /// The end of the current wait of the keepalive.
    quiet: Option<BoxFuture<'static, ()>>,
    /// The peer sent bytes since the current wait began.
    heard: bool,
    /// The current wait is for the answer to a ping.
    pinged: bool,
}

/// How long the peer has to answer the close frame of this end.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

impl fmt::Debug for Socket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Socket").field("done", &self.done).finish_non_exhaustive()
    }
}

impl Socket {
    /// Returns the next message, or `None` once the socket is closed: also after it returned an error, and 5 seconds
    /// after this end's close frame when the peer has not answered it.
    ///
    /// # Errors
    /// The peer broke the protocol, which closes the socket, the connection failed, or the peer stayed silent past the
    /// deadline of the [`Keepalive`].
    pub async fn recv(&mut self) -> Option<Result<Message, SocketError>> {
        if self.done {
            return None;
        }
        loop {
            match self.decoder.next_event() {
                Ok(Some(Event::Text(text))) => return Some(Ok(Message::Text(text))),
                Ok(Some(Event::Binary(data))) => return Some(Ok(Message::Binary(data))),
                Ok(Some(Event::Ping(payload))) => {
                    if !self.out.close_sent() && self.control(Opcode::Pong, &payload).is_err() {
                        return None;
                    }
                    continue;
                }
                Ok(Some(Event::Pong)) => continue,
                Ok(Some(Event::Close(frame))) => {
                    let code = frame.as_ref().map(|f| f.code().as_u16());
                    let reason = frame.as_ref().map(CloseFrame::reason);
                    tracing::info!(
                        websocket.close.code = code,
                        websocket.close.reason = reason,
                        "the peer closed the WebSocket"
                    );
                    // Section 5.5.1: answer with the code received, then the connection ends.
                    if !self.out.close_sent() {
                        let code = frame.as_ref().map(|f| f.code().as_u16().to_be_bytes());
                        let _ignored = self.control(Opcode::Close, code.as_ref().map_or(&[], |c| c));
                    }
                    self.closed = frame;
                    self.finish();
                    return None;
                }
                Ok(None) => {}
                Err(Violation { code, reason }) => {
                    let close = code.as_u16();
                    tracing::warn!(websocket.close.code = close, reason, "the peer broke the WebSocket protocol");
                    let frame = CloseFrame::new(code, reason);
                    closing(&frame);
                    let _ignored = self.control(Opcode::Close, &close_payload(&frame));
                    self.finish();
                    return Some(Err(SocketError::Protocol(code, reason)));
                }
            }
            let closing = self.out.close_sent();
            let deadline = if closing {
                Some(self.closing.get_or_insert_with(|| Box::pin(crate::transport::sleep(CLOSE_WAIT))))
            } else {
                let wait = self.keepalive.wait(self.pinged);
                wait.map(|wait| self.quiet.get_or_insert_with(|| Box::pin(crate::transport::sleep(wait))))
            };
            let next = match deadline {
                None => self.inbound.next().await,
                Some(deadline) => match futures_util::future::select(self.inbound.next(), deadline.as_mut()).await {
                    futures_util::future::Either::Left((next, _)) => next,
                    futures_util::future::Either::Right(((), _)) if closing => {
                        self.finish();
                        return None;
                    }
                    futures_util::future::Either::Right(((), _)) => match self.quiet_for_a_while() {
                        ControlFlow::Break(ended) => return ended,
                        ControlFlow::Continue(()) => continue,
                    },
                },
            };
            self.heard = true;
            match next {
                Some(Ok(chunk)) => self.decoder.feed(chunk),
                Some(Err(e)) => {
                    self.finish();
                    return Some(Err(SocketError::Transport(e.to_string())));
                }
                None => {
                    self.finish();
                    return None;
                }
            }
        }
    }

    /// Runs once the peer has been quiet for the interval of the [`Keepalive`]: a peer heard since the last time is
    /// alive, else it gets a ping, and one that answered no ping ends the socket. `Break` with what [`Socket::recv`]
    /// returns once the socket ended.
    fn quiet_for_a_while(&mut self) -> ControlFlow<Option<Result<Message, SocketError>>> {
        self.quiet = None;
        if std::mem::take(&mut self.heard) {
            self.pinged = false;
        } else if self.pinged {
            tracing::warn!("the peer of the WebSocket answered no ping");
            self.finish();
            return ControlFlow::Break(Some(Err(SocketError::Transport("the peer answered no ping".to_owned()))));
        } else {
            self.pinged = true;
            if self.control(Opcode::Ping, &[]).is_err() {
                self.finish();
                return ControlFlow::Break(None);
            }
        }
        ControlFlow::Continue(())
    }

    /// Returns the close frame of the peer once [`Socket::recv`] has returned `None` for it. `None` before, and when
    /// the peer closed without a code or the connection ended without a close frame.
    pub const fn close_frame(&self) -> Option<&CloseFrame> {
        self.closed.as_ref()
    }

    /// Sends one message as one frame.
    ///
    /// # Errors
    /// The socket is closed or the connection is gone.
    pub async fn send(&mut self, message: Message) -> Result<(), SocketError> {
        match message {
            Message::Text(text) => self.write(true, Opcode::Text, text.as_bytes()).await,
            Message::Binary(data) => self.write(true, Opcode::Binary, &data).await,
        }
    }

    /// Sets when the socket pings a quiet peer.
    #[cfg(any(test, feature = "client", feature = "server"))]
    pub(crate) const fn set_keepalive(&mut self, keepalive: Keepalive) {
        self.keepalive = keepalive;
    }

    /// Returns a sender of messages on this socket that another task can keep.
    pub fn sender(&self) -> Sender {
        Sender::new(self.out.clone(), self.masks.is_some())
    }

    /// Starts the closing handshake. [`Socket::recv`] then returns `None` once the peer answers.
    pub async fn close(&mut self, frame: CloseFrame) {
        closing(&frame);
        let _ignored = self.write(true, Opcode::Close, &close_payload(&frame)).await;
    }

    /// Sends a control frame that receiving owes at once, so a receive that stops early loses none.
    fn control(&mut self, opcode: Opcode, payload: &[u8]) -> Result<(), SocketError> {
        let mask = next_mask(&mut self.masks)?;
        self.out.control(opcode, payload, mask)
    }

    async fn write(&mut self, fin: bool, opcode: Opcode, payload: &[u8]) -> Result<(), SocketError> {
        let mask = next_mask(&mut self.masks)?;
        self.out.frame(fin, opcode, payload, mask).await
    }

    /// Stops reading and lets the outgoing body end once its frames are out.
    fn finish(&mut self) {
        self.done = true;
        self.out.finish();
    }
}

/// Bytes that one side wrote and the other did not take yet: the frames a socket sends, or the bytes that arrive on an
/// upgraded connection.
#[derive(Debug, Default)]
struct Queue {
    frames: BytesMut,
    /// How many writers there are: the bytes end once the last one is dropped.
    writers: usize,
    /// The writer sends no more bytes.
    finished: bool,
    /// The reader is gone: bytes have nowhere to go.
    dropped: bool,
    /// The reader, waiting for bytes.
    body: Option<Waker>,
    /// The writer, waiting for room.
    socket: Option<Waker>,
    /// A close frame went out: no frame follows it (section 5.5.1).
    close_sent: bool,
}

/// Returns the queue that `shared` refers to, locked.
fn locked(shared: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The end of a queue that writes. Dropping it ends the bytes.
#[derive(Debug)]
pub(crate) struct Writer(Arc<Mutex<Queue>>);

impl Writer {
    /// Ready once the queue has room, with an error once the reader is gone or the bytes ended.
    pub(crate) fn poll_room(&self, cx: &Context<'_>) -> Poll<Result<(), SocketError>> {
        let mut queue = locked(&self.0);
        if queue.dropped || queue.finished {
            return Poll::Ready(Err(SocketError::Closed));
        }
        if queue.frames.len() < BACKLOG {
            return Poll::Ready(Ok(()));
        }
        register(&mut queue.socket, cx);
        Poll::Pending
    }

    /// Appends one frame once the queue has room.
    pub(super) async fn frame(
        &self,
        fin: bool,
        opcode: Opcode,
        payload: &[u8],
        mask: Option<[u8; MASK_LEN]>,
    ) -> Result<(), SocketError> {
        std::future::poll_fn(|cx| self.poll_room(cx)).await?;
        self.append(fin, opcode, payload, mask)
    }

    /// Appends one control frame without waiting for room. A pong past the room of the queue is left out: a peer that
    /// pings and does not read gets an answer to a later ping (section 5.5.3).
    fn control(&self, opcode: Opcode, payload: &[u8], mask: Option<[u8; MASK_LEN]>) -> Result<(), SocketError> {
        {
            let queue = locked(&self.0);
            if queue.dropped || queue.finished {
                return Err(SocketError::Closed);
            }
            if opcode == Opcode::Pong && queue.frames.len() >= BACKLOG {
                return Ok(());
            }
        }
        self.append(true, opcode, payload, mask)
    }

    /// Appends one frame and wakes the reader. After a close frame only another close frame is no error.
    fn append(
        &self,
        fin: bool,
        opcode: Opcode,
        payload: &[u8],
        mask: Option<[u8; MASK_LEN]>,
    ) -> Result<(), SocketError> {
        let mut queue = locked(&self.0);
        if queue.close_sent {
            return if opcode == Opcode::Close { Ok(()) } else { Err(SocketError::Closed) };
        }
        queue.close_sent = opcode == Opcode::Close;
        queue.frames.reserve(encoded_len(payload.len(), mask.is_some()));
        encode(&mut queue.frames, fin, opcode, payload, mask);
        if let Some(body) = queue.body.take() {
            body.wake();
        }
        Ok(())
    }

    /// Whether a close frame went out.
    fn close_sent(&self) -> bool {
        locked(&self.0).close_sent
    }

    /// Whether no frame goes out any more: the reader is gone, the bytes ended or a close frame went out.
    fn is_closed(&self) -> bool {
        let queue = locked(&self.0);
        queue.dropped || queue.finished || queue.close_sent
    }

    /// Appends `bytes` and wakes the reader.
    #[cfg(feature = "hyper")]
    pub(crate) fn push(&self, bytes: &[u8]) {
        let mut queue = locked(&self.0);
        queue.frames.extend_from_slice(bytes);
        if let Some(body) = queue.body.take() {
            body.wake();
        }
    }

    fn finish(&self) {
        let mut queue = locked(&self.0);
        queue.finished = true;
        if let Some(body) = queue.body.take() {
            body.wake();
        }
    }
}

impl Clone for Writer {
    fn clone(&self) -> Self {
        locked(&self.0).writers += 1;
        Self(Arc::clone(&self.0))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let last = {
            let mut queue = locked(&self.0);
            queue.writers -= 1;
            queue.writers == 0
        };
        if last {
            self.finish();
        }
    }
}

/// The end of a queue that reads, as a body: all bytes written since the last poll leave in one piece.
#[derive(Debug)]
pub(crate) struct Reader(Arc<Mutex<Queue>>);

impl BodySource for Reader {
    fn poll_piece(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Bytes, ClientError>>> {
        let mut queue = locked(&self.0);
        if !queue.frames.is_empty() {
            if let Some(socket) = queue.socket.take() {
                socket.wake();
            }
            return Poll::Ready(Some(Ok(queue.frames.split().freeze())));
        }
        if queue.finished {
            return Poll::Ready(None);
        }
        register(&mut queue.body, cx);
        Poll::Pending
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut queue = locked(&self.0);
        queue.dropped = true;
        if let Some(socket) = queue.socket.take() {
            socket.wake();
        }
    }
}

/// Returns a queue: the end that writes, and the end that reads as a body.
pub(crate) fn queue() -> (Writer, Reader) {
    let shared = Arc::new(Mutex::new(Queue { writers: 1, ..Queue::default() }));
    (Writer(Arc::clone(&shared)), Reader(shared))
}

/// The body of the response that drives `session` and carries the frames that it sends.
#[cfg(feature = "server")]
struct SessionBody {
    run: Option<BoxFuture<'static, ()>>,
    frames: Reader,
}

#[cfg(feature = "server")]
impl BodySource for SessionBody {
    fn poll_piece(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Bytes, ClientError>>> {
        let this = self.get_mut();
        drive(&mut this.run, cx);
        // The frames end once the session drops its socket or the socket finishes.
        Pin::new(&mut this.frames).poll_piece(cx)
    }
}

/// Returns a socket that reads `inbound` and sends into `out`.
pub(crate) fn socket(inbound: ByteStream, out: Writer, role: Role, max_message: usize) -> Socket {
    let masks = (role == Role::Client).then(Masks::default);
    let decoder = Decoder::new(role, max_message);
    let keepalive = Keepalive::default();
    Socket {
        inbound,
        decoder,
        out,
        masks,
        done: false,
        closed: None,
        closing: None,
        keepalive,
        quiet: None,
        heard: false,
        pinged: false,
    }
}

/// Returns the body that runs `session` on a server's socket over `inbound` and carries the frames of `out`, read from
/// `frames`, out. Frames queued before the body is polled leave first.
#[cfg(feature = "server")]
pub(crate) fn session<F, Fut>(
    inbound: ByteStream,
    (out, frames): (Writer, Reader),
    max_message: usize,
    session: F,
) -> crate::Body
where
    F: FnOnce(Socket) -> Fut,
    Fut: Future<Output = ()> + MaybeSend + 'static,
{
    let role = Role::Server;
    let run: BoxFuture<'static, ()> = Box::pin(session(socket(inbound, out, role, max_message)));
    crate::Body::stream(ByteStream::new(SessionBody { run: Some(run), frames }))
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use futures_util::FutureExt;

    use super::{BACKLOG, Keepalive, Masks, Message, Opcode, Role, Sender, SocketError, locked, queue, socket};
    use crate::source::BodySource;

    /// A dropped clone of a writer, such as a dropped `Sender`, leaves the bytes open for the others.
    #[test]
    fn the_bytes_end_with_the_last_writer() {
        let (out, mut frames) = queue();
        drop(out.clone());
        let mut cx = Context::from_waker(std::task::Waker::noop());
        assert!(Pin::new(&mut frames).poll_piece(&mut cx).is_pending());
        drop(out);
        assert!(matches!(Pin::new(&mut frames).poll_piece(&mut cx), Poll::Ready(None)));
    }

    /// A socket that the peer broke returns its error once, then `None`: a loop that receives until `None` ends.
    #[cfg(feature = "server")]
    #[test]
    fn a_broken_socket_ends_after_its_error() {
        const LIMIT: usize = 16;
        const PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);
        let (ended, end) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            crate::block_on(async {
                let server = tower::service_fn(|mut req: crate::Request| async move {
                    let accepted = match crate::websocket::handshake::accept_socket(&mut req) {
                        Ok(accepted) => accepted,
                        Err(refused) => return Ok::<_, std::convert::Infallible>(refused),
                    };
                    Ok(accepted.open(LIMIT, Keepalive::never(), |mut socket| async move {
                        while socket.recv().await.is_some() {}
                    }))
                });
                let uri = "http://shop.example.com/stock".parse().unwrap();
                let (mut req, mut opening) = crate::websocket::open(uri, http::Version::HTTP_11).unwrap();
                *req.body_mut() = opening.frames().unwrap();
                let (head, body) = tower::ServiceExt::oneshot(server, req).await.unwrap().into_parts();
                let mut socket = opening.finish(&head, body.into_stream(), LIMIT).unwrap().0;
                let text = "restocked".repeat(LIMIT);
                socket.send(Message::Text(text)).await.unwrap();
                while socket.recv().await.is_some() {}
            });
            let _sent = ended.send(());
        });
        assert!(end.recv_timeout(PATIENCE).is_ok(), "the session of the server receives for ever");
    }

    /// Two sends through one shared sender both reach the peer, each frame masked by its own key.
    #[test]
    fn a_shared_sender_sends_concurrently() {
        let (out, mut frames) = queue();
        let sender = Sender::new(out, true);
        let (first, second) = crate::block_on(futures_util::future::join(
            sender.send(Message::Text("restocked".to_owned())),
            sender.send(Message::Text("sold out".to_owned())),
        ));
        assert_eq!((first, second), (Ok(()), Ok(())));
        let mut cx = Context::from_waker(std::task::Waker::noop());
        let piece = Pin::new(&mut frames).poll_piece(&mut cx);
        let both = (2 + 4 + "restocked".len()) + (2 + 4 + "sold out".len());
        assert!(matches!(piece, Poll::Ready(Some(Ok(ref b))) if b.len() == both), "{piece:?}");
    }

    /// A peer that pings and reads nothing gets no pong while the frames of this end fill the queue, and the socket
    /// still returns the message after the ping at once.
    #[test]
    fn a_ping_into_a_full_queue_does_not_hold_up_the_next_message() {
        let (out, _frames) = queue();
        locked(&out.0).frames.resize(BACKLOG, 0);
        let mut inbound = vec![0x89, 0, 0x81, 9];
        inbound.extend_from_slice(b"restocked");
        let mut socket = socket(crate::Body::from(inbound).into_stream(), out, Role::Client, BACKLOG);
        socket.set_keepalive(Keepalive::never());
        let received = socket.recv().now_or_never();
        assert!(matches!(received, Some(Some(Ok(Message::Text(ref t)))) if t == "restocked"), "{received:?}");
        assert_eq!(locked(&socket.out.0).frames.len(), BACKLOG);
    }

    /// A ping gets its pong before the message after it returns.
    #[test]
    fn a_ping_gets_its_pong() {
        let (out, _frames) = queue();
        let mut inbound = vec![0x89, 0, 0x81, 9];
        inbound.extend_from_slice(b"restocked");
        let mut socket = socket(crate::Body::from(inbound).into_stream(), out, Role::Client, BACKLOG);
        socket.set_keepalive(Keepalive::never());
        let received = socket.recv().now_or_never();
        assert!(matches!(received, Some(Some(Ok(Message::Text(ref t)))) if t == "restocked"), "{received:?}");
        assert_eq!(locked(&socket.out.0).frames.first(), Some(&0x8A));
    }

    /// The peer's close frame gets a close frame with its code back, then the socket ends.
    #[test]
    fn a_close_of_the_peer_gets_its_code_back() {
        let (out, _frames) = queue();
        let inbound = crate::Body::from(vec![0x88, 2, 0x03, 0xE8]).into_stream();
        let mut socket = socket(inbound, out, Role::Client, BACKLOG);
        socket.set_keepalive(Keepalive::never());
        assert!(matches!(socket.recv().now_or_never(), Some(None)));
        let frames = locked(&socket.out.0).frames.clone();
        assert_eq!(frames.first(), Some(&0x88), "{frames:?}");
    }

    /// A writer has room while under 64 KiB of frames wait, then waits; once the reader is gone it fails at once.
    #[test]
    fn a_writer_waits_at_64_kib_and_fails_without_a_reader() {
        let (out, frames) = queue();
        let cx = Context::from_waker(std::task::Waker::noop());
        locked(&out.0).frames.resize(60_000, 0);
        assert!(matches!(out.poll_room(&cx), Poll::Ready(Ok(()))));
        locked(&out.0).frames.resize(BACKLOG, 0);
        assert!(out.poll_room(&cx).is_pending());
        drop(frames);
        assert!(matches!(out.poll_room(&cx), Poll::Ready(Err(SocketError::Closed))));
    }

    /// A ping goes out even into a full queue, a pong only while there is room, and nothing once the reader is gone.
    #[test]
    fn only_a_pong_past_the_room_is_left_out() {
        let (out, frames) = queue();
        out.control(Opcode::Pong, b"", None).unwrap();
        assert_eq!(locked(&out.0).frames.len(), 2);
        locked(&out.0).frames.resize(BACKLOG, 0);
        out.control(Opcode::Ping, b"", None).unwrap();
        assert_eq!(locked(&out.0).frames.len(), BACKLOG + 2);
        out.control(Opcode::Pong, b"", None).unwrap();
        assert_eq!(locked(&out.0).frames.len(), BACKLOG + 2);
        drop(frames);
        assert_eq!(out.control(Opcode::Ping, b"", None), Err(SocketError::Closed));
    }

    /// After a close frame only another close frame is no error, and neither goes out.
    #[test]
    fn after_a_close_frame_only_a_close_frame_is_no_error() {
        let (out, _frames) = queue();
        out.append(true, Opcode::Close, b"", None).unwrap();
        assert_eq!(out.append(true, Opcode::Close, b"", None), Ok(()));
        assert_eq!(out.append(true, Opcode::Text, b"sold out", None), Err(SocketError::Closed));
        assert_eq!(locked(&out.0).frames.len(), 2);
    }

    /// Each of a gone reader, ended bytes and a sent close frame closes a writer.
    #[test]
    fn a_writer_closes_for_each_reason() {
        let (open, _frames) = queue();
        assert!(!open.is_closed());
        for reason in ["reader gone", "bytes ended", "close sent"] {
            let (out, _frames) = queue();
            let mut shared = locked(&out.0);
            match reason {
                "reader gone" => shared.dropped = true,
                "bytes ended" => shared.finished = true,
                _ => shared.close_sent = true,
            }
            drop(shared);
            assert!(out.is_closed(), "{reason}");
        }
    }

    /// Frames in a row get masking keys of their own.
    #[test]
    fn masking_keys_differ() {
        let mut masks = Masks::default();
        let keys: std::collections::BTreeSet<_> = (0..8).map(|_| masks.next().unwrap()).collect();
        assert!(keys.len() > 1, "{keys:?}");
    }

    /// A socket error says why the socket stopped.
    #[test]
    fn a_socket_error_says_why() {
        assert_eq!(SocketError::Closed.to_string(), "the WebSocket is closed");
        assert_eq!(SocketError::Transport("reset".to_owned()).to_string(), "the connection failed: reset");
    }

    /// Frames queued while the body waited leave in one piece: one write for a burst of answers.
    #[test]
    fn queued_frames_leave_in_one_piece() {
        let (out, mut frames) = queue();
        locked(&out.0).frames.extend_from_slice(b"ab");
        locked(&out.0).frames.extend_from_slice(b"cd");
        let mut cx = Context::from_waker(std::task::Waker::noop());
        let piece = Pin::new(&mut frames).poll_piece(&mut cx);
        assert!(matches!(piece, Poll::Ready(Some(Ok(ref b))) if b == "abcd"), "{piece:?}");
    }
}
