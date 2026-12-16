//! The socket that a session reads and writes, and the body that carries its frames out.

use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;

use super::decoder::{Decoder, Event, Role, Violation};
use super::frame::{MASK_LEN, MAX_CONTROL, Opcode, encode, encoded_len};
use super::{CloseCode, CloseFrame};
use crate::source::BodySource;
#[cfg(feature = "server")]
use crate::source::drive;
use crate::{ByteStream, ClientError};
#[cfg(feature = "server")]
use crate::{MaybeSend, Pending};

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

/// Sends messages on a [`Socket`] from outside the loop that receives: from [`Socket::sender`].
///
/// Each clone queues its frames behind those of the socket. Once the socket is closed every send fails.
pub struct Sender {
    out: Writer,
    masks: Option<Masks>,
}

impl Sender {
    /// Returns a sender into `out`. `masked`: it sends as a client, each frame masked.
    fn new(out: Writer, masked: bool) -> Self {
        Self { out, masks: masked.then(Masks::default) }
    }

    /// Sends one message as one frame.
    ///
    /// # Errors
    /// The socket is closed.
    pub async fn send(&mut self, message: Message) -> Result<(), SocketError> {
        let mask = self.masks.as_mut().map(Masks::next).transpose()?;
        let (opcode, payload): (Opcode, &[u8]) = match &message {
            Message::Text(text) => (Opcode::Text, text.as_bytes()),
            Message::Binary(data) => (Opcode::Binary, data),
        };
        self.out.frame(true, opcode, payload, mask).await
    }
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
/// it is over.
pub struct Socket {
    inbound: ByteStream,
    decoder: Decoder,
    out: Writer,
    masks: Option<Masks>,
    close_sent: bool,
    done: bool,
    /// The close frame of the peer.
    closed: Option<CloseFrame>,
}

impl fmt::Debug for Socket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Socket").field("close_sent", &self.close_sent).field("done", &self.done).finish_non_exhaustive()
    }
}

impl Socket {
    /// Returns the next message, or `None` once the socket is closed.
    ///
    /// # Errors
    /// The peer broke the protocol, which closes the socket, or the connection failed.
    pub async fn recv(&mut self) -> Option<Result<Message, SocketError>> {
        loop {
            match self.decoder.next_event() {
                Ok(Some(Event::Text(text))) => return Some(Ok(Message::Text(text))),
                Ok(Some(Event::Binary(data))) => return Some(Ok(Message::Binary(data))),
                Ok(Some(Event::Ping(payload))) => {
                    if !self.close_sent && self.write(true, Opcode::Pong, &payload).await.is_err() {
                        return None;
                    }
                    continue;
                }
                Ok(Some(Event::Pong)) => continue,
                Ok(Some(Event::Close(frame))) => {
                    // Section 5.5.1: answer with the code received, then the connection ends.
                    if !self.close_sent {
                        let code = frame.as_ref().map(|f| f.code.0.to_be_bytes());
                        let _ignored = self.write(true, Opcode::Close, code.as_ref().map_or(&[], |c| c)).await;
                        self.close_sent = true;
                    }
                    self.closed = frame;
                    self.finish();
                    return None;
                }
                Ok(None) if self.done => return None,
                Ok(None) => {}
                Err(Violation { code, reason }) => {
                    self.close(CloseFrame { code, reason: reason.to_owned() }).await;
                    self.finish();
                    return Some(Err(SocketError::Protocol(code, reason)));
                }
            }
            match self.inbound.next().await {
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
        if self.close_sent {
            return Err(SocketError::Closed);
        }
        match message {
            Message::Text(text) => self.write(true, Opcode::Text, text.as_bytes()).await,
            Message::Binary(data) => self.write(true, Opcode::Binary, &data).await,
        }
    }

    /// Returns a sender of messages on this socket that another task can keep.
    pub fn sender(&self) -> Sender {
        Sender::new(self.out.clone(), self.masks.is_some())
    }

    /// Starts the closing handshake. [`Socket::recv`] then returns `None` once the peer answers.
    pub async fn close(&mut self, frame: CloseFrame) {
        if self.close_sent {
            return;
        }
        let mut payload = frame.code.0.to_be_bytes().to_vec();
        let room = MAX_CONTROL - payload.len();
        // A reason past 123 bytes is cut at a character boundary.
        let cut = frame.reason.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|end| *end <= room).last();
        payload.extend_from_slice(frame.reason.as_bytes().get(..cut.unwrap_or(0)).unwrap_or_default());
        let _ignored = self.write(true, Opcode::Close, &payload).await;
        self.close_sent = true;
    }

    async fn write(&mut self, fin: bool, opcode: Opcode, payload: &[u8]) -> Result<(), SocketError> {
        let mask = self.masks.as_mut().map(Masks::next).transpose()?;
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
}

/// Stores `cx`'s waker in `slot` unless it is there already.
fn register(slot: &mut Option<Waker>, cx: &Context<'_>) {
    if !slot.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
        *slot = Some(cx.waker().clone());
    }
}

/// Returns the queue that `shared` refers to, locked.
fn locked(shared: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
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
        let mut queue = locked(&self.0);
        queue.frames.reserve(encoded_len(payload.len(), mask.is_some()));
        encode(&mut queue.frames, fin, opcode, payload, mask);
        if let Some(body) = queue.body.take() {
            body.wake();
        }
        Ok(())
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
    run: Option<Pending<'static, ()>>,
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
    Socket { inbound, decoder, out, masks, close_sent: false, done: false, closed: None }
}

/// Returns the body that runs `session` on a socket over `inbound` and carries its frames out.
#[cfg(feature = "server")]
pub(crate) fn session<F, Fut>(inbound: ByteStream, role: Role, max_message: usize, session: F) -> crate::Body
where
    F: FnOnce(Socket) -> Fut,
    Fut: Future<Output = ()> + MaybeSend + 'static,
{
    let (out, frames) = queue();
    let run: Pending<'static, ()> = Box::pin(session(socket(inbound, out, role, max_message)));
    crate::Body::stream(ByteStream::new(SessionBody { run: Some(run), frames }))
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use super::{locked, queue};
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
