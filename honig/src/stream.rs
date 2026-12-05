//! Bodies that arrive or leave a piece at a time.

use std::borrow::Cow;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};

use futures_core::Stream;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::checks::InstanceLocation;
use crate::codec::{sse_boundary, sse_comment_only, sse_item, sse_state};
use crate::message::Message;
use crate::source::{Blob, BodySource, ByteStream, Feed, Slot, Sse, put_slot, take_slot};
use crate::text::decode_err;
use crate::transport::Pending;
use crate::{Body, ClientError, Request, codec::json_seq_encode, codec::jsonl_encode, codec::sse_encode};

mod state;
use state::State;
use std::collections::BTreeSet;
use std::time::Duration;

/// The byte order mark that an SSE stream may start with. It is not part of the first event.
const BOM: &str = "\u{feff}";

/// What a generated method that streams returns: `<op>` for a sequence, `<op>_stream` for a binary body or for a
/// sequence that the operation also declares as a whole body.
///
/// A success status gives the body as it arrives. Any other status that the description declares gives the
/// `Response` of the operation, decoded whole. A status that the description does not declare is
/// `ClientError::UnexpectedStatus`.
#[derive(Debug)]
pub enum Streamed<S, R> {
    /// A success status: the body's chunks or items as they arrive.
    Ok(S),
    /// Another declared status such as an error or a redirect. It is decoded whole.
    Whole(R),
}

/// A sequential body (JSON Lines, `json-seq` or SSE): every item in memory or items that arrive or leave one at a
/// time.
///
/// Build one from a `Vec` with `Items::from`, or from items produced later with [`Items::stream`] and
/// [`Items::events`]. A client method that decodes the whole body returns a list: [`Items::into_list`] gives it back.
/// Server handlers receive a sequential request body as it arrives: an upload of events is never buffered whole.
/// `Items` is a `Stream` of its items. Read them one at a time with [`Items::recv`].
///
/// Its variants are private, so a list has one way in:
///
/// ```compile_fail
/// let _ = honig::Items::<u8>::List(vec![1]);
/// ```
#[derive(Debug, Clone)]
pub struct Items<T>(Held<T>);

/// Where the items of [`Items`] are.
#[derive(Debug, Clone)]
enum Held<T> {
    /// Every item in memory.
    List(Vec<T>),
    /// Items still to come: a request body the server has not consumed or items that your code produces.
    Stream(ItemStream<T>),
    /// Items and comments that your code produces while the response is sent. A `text/event-stream` writes a comment
    /// as `: text` and clients skip it. This is a keep-alive on an idle stream. Other framings drop it.
    Events(ItemStream<Sse<T>>),
}

impl<T> Items<T> {
    /// Returns the items that `items` produces while the body is sent.
    pub fn stream<S: Stream<Item = T> + Send + 'static>(items: S) -> Self {
        Self(Held::Stream(ItemStream::produced(Box::pin(items))))
    }

    /// Returns the items that `producer` sends while the body is sent: `out.send(item).await` sends one. The producer
    /// runs as the body is polled, so it needs no runtime to spawn it. When the client leaves, the body is dropped and
    /// the producer with it.
    pub fn produce<F, Fut>(producer: F) -> Self
    where
        T: Send + 'static,
        F: FnOnce(ItemSink<T>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::stream(Produced::new(producer))
    }

    /// Returns the records that `producer` sends while the response is sent, as [`Items::produce`] does for items:
    /// items, events with an `id`, comments and `retry` fields.
    pub fn produce_events<F, Fut>(producer: F) -> Self
    where
        T: Send + 'static,
        F: FnOnce(ItemSink<Sse<T>>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::events(Produced::new(producer))
    }

    /// Returns the records that `records` produces while the response is sent: items, events with an `id`, comments and
    /// `retry` fields. An empty comment goes out after each quiet 15 seconds: see [`Items::heartbeat`].
    pub fn events<S: Stream<Item = Sse<T>> + Send + 'static>(records: S) -> Self {
        Self(Held::Events(ItemStream::with(Inner::Produced { feed: Box::pin(records), heartbeat: Some(HEARTBEAT) })))
    }

    /// Returns the items if they are in memory.
    pub fn into_list(self) -> Option<Vec<T>> {
        match self.0 {
            Held::List(v) => Some(v),
            Held::Stream(_) | Held::Events(_) => None,
        }
    }
}

impl<T: Send + 'static> Items<T> {
    /// Returns `records` that are already in memory as the records of the response: items, events with an `id`,
    /// comments and `retry` fields. They are collected first, so the iterator may borrow.
    pub fn from_events(records: impl IntoIterator<Item = Sse<T>>) -> Self {
        Self::events(futures_util::stream::iter(Vec::from_iter(records)))
    }

    /// Sends `after` as the `retry` field before the first record: how long clients wait before they reconnect. Only
    /// `Events` has a `retry` field.
    #[must_use]
    pub fn retry(self, after: Duration) -> Self {
        let first = futures_util::stream::once(std::future::ready(Sse::Retry(after)));
        self.map_events(|feed| Box::pin(futures_util::StreamExt::chain(first, feed)))
    }

    /// Sends an empty comment whenever no record came for `every`, instead of 15 seconds. Proxies and load balancers
    /// that close an idle connection then keep it open, and the server notices a client that left. Clients skip the
    /// comment. Only `Events` has comments.
    #[must_use]
    pub fn heartbeat(self, every: Duration) -> Self {
        self.set_heartbeat(Some(every))
    }

    /// Sends no comment on a quiet stream.
    #[must_use]
    pub fn no_heartbeat(self) -> Self {
        self.set_heartbeat(None)
    }

    fn set_heartbeat(self, every: Option<Duration>) -> Self {
        if let Held::Events(records) = &self.0 {
            records.heartbeat(|heartbeat| *heartbeat = every);
        }
        self
    }

    /// Returns `Events` with `f` around the stream that produces them. Other items stay as they are.
    fn map_events(self, f: impl FnOnce(Feed<Sse<T>>) -> Feed<Sse<T>>) -> Self {
        Self(match self.0 {
            Held::Events(records) => match records.take_inner() {
                Some(Inner::Produced { feed, heartbeat }) => {
                    Held::Events(ItemStream::with(Inner::Produced { feed: f(feed), heartbeat }))
                }
                other => {
                    if let Some(inner) = other {
                        put_slot(&records.0, inner);
                    }
                    Held::Events(records)
                }
            },
            other @ (Held::List(_) | Held::Stream(_)) => other,
        })
    }
}

/// Each item of the list, each item that arrives or each item produced. An item that arrives may fail to decode or
/// break a constraint and the next may still arrive. A body that broke off or went past the `max_body_bytes` of the
/// server ends after its error. `?` in a handler turns either into an [`ApiError`](crate::ApiError) with its status.
impl<T: DeserializeOwned + Send + 'static> Stream for Items<T> {
    type Item = Result<T, ClientError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut self.get_mut().0;
        if let Held::List(v) = this {
            let items = futures_util::stream::iter(std::mem::take(v));
            *this = Held::Stream(ItemStream::produced(Box::pin(items)));
        }
        match this {
            Held::List(_) => Poll::Ready(None),
            Held::Stream(items) => Pin::new(items).poll_next(cx),
            Held::Events(records) => loop {
                match ready!(records.poll_with(cx, |_, _| Poll::Ready(None))) {
                    Some(Ok(Sse::Item(item) | Sse::Event { item, .. })) => return Poll::Ready(Some(Ok(item))),
                    Some(Ok(Sse::Retry(_) | Sse::Comment(_))) => {}
                    Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                    None => return Poll::Ready(None),
                }
            },
        }
    }
}

impl<T: DeserializeOwned + Send + 'static> Items<T> {
    /// Waits for the next item: `None` once the body has ended. It is the `next` of the `Stream`, with no trait to
    /// import.
    pub async fn recv(&mut self) -> Option<Result<T, ClientError>> {
        futures_util::StreamExt::next(self).await
    }
}

impl<T: Serialize + DeserializeOwned + Send + 'static> Items<T> {
    /// Returns every item in one list.
    ///
    /// # Errors
    /// The first item that fails as in the `Stream` of `Items`.
    pub async fn collect(mut self) -> Result<Vec<T>, ClientError> {
        if let Held::List(v) = self.0 {
            return Ok(v);
        }
        let mut out = vec![];
        while let Some(item) = futures_util::StreamExt::next(&mut self).await {
            out.push(item?);
        }
        Ok(out)
    }

    /// Returns the body as a request or a response carries it. It is encoded at once or as items framed as they are
    /// produced. An arriving body is passed on as it arrives. That is the bytes not consumed yet and unchecked.
    ///
    /// # Errors
    /// An item of a list does not encode. Or `framing` is `Multipart`, which is only decoded.
    pub fn into_body(self, framing: Framing) -> Result<Body, ClientError> {
        let items = match self.0 {
            Held::List(v) => {
                let body = match framing {
                    Framing::JsonLines => jsonl_encode(&v)?,
                    Framing::JsonSeq => json_seq_encode(&v)?,
                    Framing::Sse => sse_encode(&v)?,
                    #[cfg(feature = "multipart")]
                    Framing::Multipart => return Err(not_encoded()),
                };
                return Ok(Body::new(body));
            }
            Held::Events(records) => {
                let beat = records.heartbeat(|heartbeat| *heartbeat).flatten();
                let stream = records.take_feed().map(|feed| match beat {
                    Some(every) => Box::pin(crate::transport::heartbeat(feed, every, || Sse::Comment(String::new()))),
                    None => feed,
                });
                let stream = stream.map(|s| ByteStream::new(Framed::new(s, framing, frame_record::<T>)));
                return Ok(Body::stream(stream.unwrap_or_default()));
            }
            Held::Stream(items) => items,
        };
        let stream = match items.take_inner() {
            Some(Inner::Produced { feed, .. }) => ByteStream::new(Framed::new(feed, framing, frame_one::<T>)),
            Some(Inner::Decoding(decoder)) => {
                let (read, rest) = decoder.into_unread();
                ByteStream::new(crate::source::Leftover(Some(bytes::Bytes::from(read)), rest.take_source()))
            }
            None => ByteStream::default(),
        };
        Ok(Body::stream(stream))
    }
}

impl<T: DeserializeOwned> Items<T> {
    /// Returns a sequential request body as the server received it: arriving when the adapter left it unread in
    /// `stream`, else decoded from `body`.
    ///
    /// # Errors
    /// `body` does not decode.
    pub fn received(body: &[u8], stream: &ByteStream, framing: Framing) -> Result<Self, ClientError> {
        if let Some(source) = stream.take_source() {
            return Ok(Self(Held::Stream(ItemStream::new(REQUEST, ByteStream::pinned(source), framing))));
        }
        decode_whole(body, framing).map(|v| Self(Held::List(v)))
    }

    /// Checks the sequence against `limits`: a list at once, an arriving one as its items arrive.
    ///
    /// # Errors
    /// A list that does not meet them.
    #[doc(hidden)]
    pub fn limited(self, limits: Limits) -> Result<Self, ClientError>
    where
        T: Serialize,
    {
        Ok(Self(match self.0 {
            Held::List(items) => Held::List(limit_items(REQUEST, items, limits)?),
            Held::Stream(items) => Held::Stream(items.limited(limits)),
            // Items that your code produces are not checked.
            events @ Held::Events(_) => events,
        }))
    }

    /// Returns [`Items::received`] with the text of the library formats of each item checked first, as `H` says
    /// (`__private::formats`).
    ///
    /// # Errors
    /// `body` does not decode.
    pub fn received_validated<H: for<'de> crate::formats::Holds<'de, T>>(
        body: &[u8],
        stream: &ByteStream,
        framing: Framing,
    ) -> Result<Self, ClientError> {
        type Validated<T, H> = crate::formats::Validated<T, H>;
        if let Some(source) = stream.take_source() {
            let items = ItemStream::new(REQUEST, ByteStream::pinned(source), framing).validated::<H>();
            return Ok(Self(Held::Stream(items)));
        }
        let items: Vec<Validated<T, H>> = decode_whole(body, framing)?;
        Ok(Self(Held::List(items.into_iter().map(Validated::into_inner).collect())))
    }
}

/// Decodes a whole request body in `framing`.
fn decode_whole<T: DeserializeOwned>(body: &[u8], framing: Framing) -> Result<Vec<T>, ClientError> {
    match framing {
        Framing::JsonLines => crate::codec::jsonl_decode(REQUEST, body),
        Framing::JsonSeq => crate::codec::json_seq_decode(REQUEST, body),
        Framing::Sse => crate::codec::sse_decode(REQUEST, body),
        #[cfg(feature = "multipart")]
        Framing::Multipart => Err(not_encoded()),
    }
}

/// The status a request body decodes with: there is no response yet.
const REQUEST: Option<u16> = None;

/// What the producer of [`Items::produce`] sends its items to.
#[derive(Debug)]
pub struct ItemSink<T>(Arc<Mutex<Option<T>>>);

impl<T> ItemSink<T> {
    /// Sends `item`. It returns once the body has taken it.
    pub async fn send(&self, item: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(item);
        let mut taken = false;
        // The first poll hands the item to the body, which polls the producer again once it sent it.
        std::future::poll_fn(|_| if std::mem::replace(&mut taken, true) { Poll::Ready(()) } else { Poll::Pending })
            .await;
    }
}

/// The stream of what a producer sends: it polls the producer and yields each item that it sent.
struct Produced<T> {
    slot: Arc<Mutex<Option<T>>>,
    producer: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl<T> Produced<T> {
    fn new<F, Fut>(producer: F) -> Self
    where
        F: FnOnce(ItemSink<T>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(None));
        Self { producer: Some(Box::pin(producer(ItemSink(Arc::clone(&slot))))), slot }
    }

    fn take(&self) -> Option<T> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl<T> Stream for Produced<T> {
    type Item = T;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let this = self.get_mut();
        let Some(producer) = this.producer.as_mut() else { return Poll::Ready(None) };
        let done = producer.as_mut().poll(cx).is_ready();
        if done {
            this.producer = None;
        }
        match this.take() {
            Some(item) => Poll::Ready(Some(item)),
            None if done => Poll::Ready(None),
            None => Poll::Pending,
        }
    }
}

impl<T> Unpin for Produced<T> {}

/// No item is pinned: each is moved out of a list, a decoder or a boxed stream.
impl<T> Unpin for Items<T> {}

impl<T> From<Vec<T>> for Items<T> {
    fn from(v: Vec<T>) -> Self {
        Self(Held::List(v))
    }
}

impl<T: PartialEq> PartialEq for Items<T> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Held::List(a), Held::List(b)) => a == b,
            (Held::Stream(a), Held::Stream(b)) => a.same(b),
            (Held::Events(a), Held::Events(b)) => a.same(b),
            (Held::List(_) | Held::Stream(_) | Held::Events(_), _) => false,
        }
    }
}

impl<T: Eq> Eq for Items<T> {}

/// Returns the error of a multipart body to encode: `Framing::Multipart` only decodes. A server returns a multipart
/// body whole from a list.
#[cfg(feature = "multipart")]
fn not_encoded() -> ClientError {
    ClientError::Encode("a multipart body is written whole, not item by item".to_owned())
}

/// Returns where `needle` first starts in `hay`.
#[cfg(feature = "multipart")]
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(hay, needle)
}

/// Appends one item in a framing to `out`.
fn frame_one<T: Serialize>(item: &T, framing: Framing, out: &mut Vec<u8>) -> Result<(), ClientError> {
    match framing {
        Framing::JsonLines => crate::codec::jsonl_write(out, item),
        Framing::JsonSeq => crate::codec::json_seq_write(out, item),
        Framing::Sse => crate::codec::sse_write(out, item),
        #[cfg(feature = "multipart")]
        Framing::Multipart => Err(not_encoded()),
    }
}

/// Appends one [`Sse`] record in a framing to `out`. An `id`, an event name, a `retry` or a comment exists only in
/// `text/event-stream`.
fn frame_record<T: Serialize>(record: &Sse<T>, framing: Framing, out: &mut Vec<u8>) -> Result<(), ClientError> {
    match record {
        Sse::Event { id, event, item } if framing == Framing::Sse => {
            for (key, value) in [("id", id), ("event", event)] {
                if let Some(value) = value {
                    crate::codec::push_field(out, key, value)?;
                }
            }
            frame_one(item, framing, out)
        }
        Sse::Item(item) | Sse::Event { item, .. } => frame_one(item, framing, out),
        Sse::Retry(wait) if framing == Framing::Sse => {
            crate::codec::push_text(out, &["retry: ", &wait.as_millis().to_string(), "\n\n"]);
            Ok(())
        }
        Sse::Comment(text) if framing == Framing::Sse => {
            for line in crate::codec::text_lines(text) {
                crate::codec::push_text(out, &[": ", line, "\n"]);
            }
            out.push(b'\n');
            Ok(())
        }
        Sse::Comment(_) | Sse::Retry(_) => Ok(()),
    }
}

/// The bytes of encoded items that one piece of a streamed body may gather. Items already produced go out together.
/// They do not get one piece (and one HTTP chunk) each.
const BATCH: usize = 16 << 10;

/// Encodes each item that your code produces with `frame` as the body is sent. A piece contains the items that are
/// ready when it is cut up to [`BATCH`] bytes. An iterator fills whole pieces. A feed that waits for its next item
/// sends each item at once.
struct Framed<T> {
    items: Feed<T>,
    framing: Framing,
    frame: Frame<T>,
    /// An item that failed to encode after others in the same piece: sent as the next piece.
    failed: Option<ClientError>,
    /// The items ended after the last piece was cut.
    ended: bool,
}

/// Appends one item in a framing to the piece that is being gathered.
type Frame<T> = fn(&T, Framing, &mut Vec<u8>) -> Result<(), ClientError>;

impl<T> Framed<T> {
    fn new(items: Feed<T>, framing: Framing, frame: Frame<T>) -> Self {
        Self { items, framing, frame, failed: None, ended: false }
    }
}

impl<T: 'static> BodySource for Framed<T> {
    fn poll_piece(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<bytes::Bytes, ClientError>>> {
        let this = self.get_mut();
        if let Some(e) = this.failed.take() {
            return Poll::Ready(Some(Err(e)));
        }
        // Every item of the piece is written into it: no buffer per item.
        let mut piece = vec![];
        while !this.ended && piece.len() < BATCH {
            match this.items.as_mut().poll_next(cx) {
                Poll::Ready(Some(item)) => {
                    let whole = piece.len();
                    if let Err(e) = (this.frame)(&item, this.framing, &mut piece) {
                        // What the item wrote before it failed is not sent. The error goes after what is gathered.
                        piece.truncate(whole);
                        if piece.is_empty() {
                            return Poll::Ready(Some(Err(e)));
                        }
                        this.failed = Some(e);
                        break;
                    }
                }
                Poll::Ready(None) => this.ended = true,
                // Not ready. What is gathered goes now. The item that is still coming is polled next.
                Poll::Pending if piece.is_empty() => return Poll::Pending,
                Poll::Pending => break,
            }
        }
        Poll::Ready((!piece.is_empty()).then(|| Ok(bytes::Bytes::from(piece))))
    }
}

/// Puts sequential `items` into a request or a response. They are encoded at once or streamed as they are produced.
///
/// # Errors
/// An item of a `List` does not encode.
pub fn set_items<T: Serialize + DeserializeOwned + Send + 'static>(
    message: &mut impl Message,
    content_type: impl Into<Cow<'static, str>>,
    items: Items<T>,
    framing: Framing,
) -> Result<(), ClientError> {
    message.set_body(content_type, items.into_body(framing)?);
    Ok(())
}

/// Puts a binary body into a request or a response at once or streamed chunk by chunk.
pub fn set_blob(message: &mut impl Message, content_type: impl Into<Cow<'static, str>>, blob: Blob) {
    message.set_body(content_type, blob.into_body());
}

/// Puts a binary body declared as a range (`image/*`, `*/*`) into a request or a response.
///
/// It goes out as the media type of the blob when that fits the range. Otherwise as `application/octet-stream`: no
/// `Content-Type` may contain a wildcard.
pub fn set_blob_in(message: &mut impl Message, range: &str, blob: Blob) {
    let media: Cow<'static, str> = match blob.media() {
        Some(m) if crate::media::media_matches(m, range) && !m.contains('*') => m.to_owned().into(),
        _ => "application/octet-stream".into(),
    };
    message.set_body(media, blob.into_body());
}

/// How items of a sequential media type are separated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Framing {
    /// `application/jsonl`: one JSON value per line.
    JsonLines,
    /// `application/json-seq` (RFC 7464): RS, JSON, LF.
    JsonSeq,
    /// `text/event-stream`: events separated by a blank line.
    Sse,
    /// `multipart/mixed` and `multipart/byteranges` (an `itemSchema`). One item per part between the delimiters of
    /// the boundary of the response. Decoding only. A server returns such a body whole.
    #[cfg(feature = "multipart")]
    Multipart,
}

/// How long an event stream waits before it reconnects. This applies until the server sends a `retry` field.
const RETRY: Duration = Duration::from_secs(3);

/// The longest wait that [`backoff`] grows to. A longer `retry` wins.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// Failed reconnections that double the wait: 64 times `RETRY` is past [`MAX_BACKOFF`] already.
const MAX_DOUBLINGS: u32 = 6;

/// Returns the wait before a reconnection. It is the `retry` of the stream doubled for each failed reconnection in a
/// row. It stops at a minute or at `retry` if that is longer.
fn backoff(retry: Duration, failures: u32) -> Duration {
    retry.saturating_mul(1 << failures.min(MAX_DOUBLINGS)).min(retry.max(MAX_BACKOFF))
}

/// What a reconnection of an event stream got.
pub enum Reconnected {
    /// The stream again: its body.
    Open(ByteStream),
    /// `204 No Content`: the server ends the stream.
    Done,
    /// The request failed or the server is busy (`429`) or failing (`5xx`). Wait and then try again.
    Retry(ClientError),
    /// Another status or a body that is not an event stream. The stream ends.
    Fatal(ClientError),
}

impl fmt::Debug for Reconnected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(_) => f.write_str("Open(..)"),
            Self::Done => f.write_str("Done"),
            Self::Retry(e) => f.debug_tuple("Retry").field(e).finish(),
            Self::Fatal(e) => f.debug_tuple("Fatal").field(e).finish(),
        }
    }
}

/// A reconnection of an event stream under way.
pub type Connecting = Pending<'static, Reconnected>;

/// Sends the request of an event stream again. It resumes after the last event that it received.
pub trait Reconnect: crate::transport::MaybeSend {
    /// Returns the request again with `Last-Event-ID` when `last_event_id` is not empty.
    fn connect(&mut self, last_event_id: &str) -> Connecting;
}

/// Returns the request that a generated method that streams sent. A reconnection uses it. `None` when its body was streamed
/// because that cannot be sent twice.
pub fn resendable(req: &Request) -> Option<Request> {
    (!req.body().is_streamed()).then(|| crate::message::copy_request(req))
}

/// Items of a sequential body that arrive or leave one at a time.
///
/// They are a request body that the server has not consumed, a response body that a client consumes as it arrives, or
/// items that your code produces. It is a `Stream` of items. Read them one at a time with [`ItemStream::recv`]. Clones
/// share it: what one consumes the others do not.
///
/// An arriving item is decoded where it lies as bytes arrive. A `text/event-stream` keeps the last event ID and
/// reconnection time of the stream from every block that it parses. The WHATWG `EventSource` does the same. A stream
/// that a generated method returns also reconnects.
///
/// An item that does not decode is an `Err`, and the items after it still arrive. The `minItems`, `maxItems` and
/// `uniqueItems` of the sequence apply as items arrive: an item past `maxItems`, an item that already arrived under
/// `uniqueItems` and an end before `minItems` are each an `Err`.
#[cfg_attr(feature = "client", doc = "See [`ItemStream::reconnecting`].")]
pub struct ItemStream<T>(Slot<Inner<T>>);

/// Reads the next item of an arriving body.
type Decode<T> = fn(&mut Decoder<T>, &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>>;

/// What an [`ItemStream`] pulls from.
pub(crate) enum Inner<T> {
    /// Items decoded from a body as it arrives.
    Decoding(Box<Decoder<T>>),
    /// Items that your code produces. `heartbeat`: the quiet time after which an event stream sends a comment.
    Produced { feed: Feed<T>, heartbeat: Option<Duration> },
}

/// How long an event stream stays quiet before it sends an empty comment, unless [`Items::heartbeat`] sets another
/// time. It is the interval that the HTML standard suggests for server-sent events. Common proxies close a connection
/// that is idle for 60 seconds.
const HEARTBEAT: Duration = Duration::from_secs(15);

/// No item is pinned: each is decoded or pulled out of a boxed stream.
impl<T> Unpin for ItemStream<T> {}

impl<T> Clone for ItemStream<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> fmt::Debug for ItemStream<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("ItemStream");
        if let Ok(held) = self.0.lock()
            && let Some(Inner::Decoding(items)) = held.as_ref()
        {
            d.field("status", &items.status).field("framing", &items.state.framing());
            if let State::Sse(sse) = &items.state {
                d.field("last_event_id", &sse.last_event_id).field("retry", &sse.retry);
            }
        }
        d.finish_non_exhaustive()
    }
}

impl<T> ItemStream<T> {
    fn with(inner: Inner<T>) -> Self {
        Self(crate::source::shared(inner))
    }

    /// Returns the items of `feed`.
    pub(crate) fn produced(feed: Feed<T>) -> Self {
        Self::with(Inner::Produced { feed, heartbeat: None })
    }

    /// Runs `f` on the heartbeat of items that your code produces. `None` for a body that arrives.
    fn heartbeat<R>(&self, f: impl FnOnce(&mut Option<Duration>) -> R) -> Option<R> {
        let mut held = self.0.lock().ok()?;
        match held.as_mut()? {
            Inner::Produced { heartbeat, .. } => Some(f(heartbeat)),
            Inner::Decoding(_) => None,
        }
    }

    /// Returns whether both are the same stream: clones share it.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Returns what the stream pulls from. `None` once something else moved it out.
    pub(crate) fn take_inner(&self) -> Option<Inner<T>> {
        take_slot(&self.0)
    }

    /// Returns the items that your code produces. `None` for a body that arrives.
    pub(crate) fn take_feed(&self) -> Option<Feed<T>> {
        match self.take_inner()? {
            Inner::Produced { feed, .. } => Some(feed),
            decoding @ Inner::Decoding(_) => {
                put_slot(&self.0, decoding);
                None
            }
        }
    }

    /// Runs `f` on the decoder of an arriving body. `None` for items that your code produces.
    fn decoder<R>(&self, f: impl FnOnce(&mut Decoder<T>) -> R) -> Option<R> {
        let mut held = self.0.lock().ok()?;
        match held.as_mut()? {
            Inner::Decoding(items) => Some(f(items)),
            Inner::Produced { .. } => None,
        }
    }

    /// Returns the `id` of the last event parsed from any block. A reconnection sends it as `Last-Event-ID`. It is
    /// empty before the first one and after an `id` field with no value.
    pub fn last_event_id(&self) -> String {
        self.decoder(|items| items.state.sse().map(|sse| sse.last_event_id.clone())).flatten().unwrap_or_default()
    }

    /// Returns how long the stream waits before it reconnects: 3 seconds until the server sends a `retry` field.
    pub fn retry(&self) -> Duration {
        self.decoder(|items| items.state.sse().map(|sse| sse.retry)).flatten().unwrap_or(RETRY)
    }

    /// Returns the HTTP status of the response. `None` for a request body and for items that your code produces.
    pub fn status(&self) -> Option<http::StatusCode> {
        self.decoder(|items| items.status).flatten().and_then(|s| s.try_into().ok())
    }

    /// Ends the stream after `n` reconnections in a row fail. Without this it tries for ever.
    #[must_use]
    pub fn max_retries(self, n: u32) -> Self {
        self.decoder(|items| items.state.sse().map(|sse| sse.max_retries = Some(n)));
        self
    }

    /// Ends the stream where the body ends. Do not reconnect.
    #[must_use]
    pub fn no_reconnect(self) -> Self {
        self.decoder(|items| items.state.sse().map(|sse| sse.reconnect = None));
        self
    }

    /// Sends the request again through `reconnect` when an event stream ends or breaks off.
    #[cfg(feature = "client")]
    pub(crate) fn set_reconnect(&self, reconnect: Box<dyn Reconnect>, last_event_id: Option<&str>) {
        self.decoder(|items| {
            if let Some(sse) = items.state.sse() {
                if let Some(id) = last_event_id {
                    id.clone_into(&mut sse.last_event_id);
                }
                sse.reconnect = Some(reconnect);
            }
        });
    }

    /// Polls what the stream pulls from. `decode` decodes an arriving body. Usually no clone shares the stream. Then it
    /// is polled without the lock.
    fn poll_with(&mut self, cx: &mut Context<'_>, decode: Decode<T>) -> Poll<Option<Result<T, ClientError>>> {
        let poll = |held: &mut Option<Inner<T>>, cx: &mut Context<'_>| match held.as_mut() {
            Some(Inner::Decoding(items)) => decode(items, cx),
            Some(Inner::Produced { feed, .. }) => feed.as_mut().poll_next(cx).map(|item| item.map(Ok)),
            None => Poll::Ready(None),
        };
        if let Some(held) = Arc::get_mut(&mut self.0).and_then(|m| m.get_mut().ok()) {
            return poll(held, cx);
        }
        match self.0.lock() {
            Ok(mut held) => poll(&mut held, cx),
            Err(_) => Poll::Ready(None),
        }
    }
}

impl<T: DeserializeOwned> ItemStream<T> {
    /// Creates items of `body`. It is a response with this status.
    pub fn new(status: Option<u16>, body: ByteStream, framing: Framing) -> Self {
        Self::with(Inner::Decoding(Box::new(Decoder::new(status, body, State::of(framing)))))
    }

    /// Reads each item with the text of its library formats matched against the format first, as `H` says
    /// (`__private::formats`).
    #[doc(hidden)]
    #[must_use]
    pub fn validated<H: for<'de> crate::formats::Holds<'de, T>>(self) -> Self {
        self.decoder(|items| items.item = read_validated::<T, H>);
        self
    }

    /// Checks the sequence against `limits` as its items arrive.
    #[doc(hidden)]
    #[must_use]
    pub fn limited(self, limits: Limits) -> Self
    where
        T: Serialize,
    {
        let key: fn(&T) -> Option<String> = crate::checks::unique_key::<T>;
        self.decoder(|items| {
            items.counted = Some(Box::new(Counted { limits, count: 0, seen: BTreeSet::new(), key, short: false }));
        });
        self
    }

    /// Returns the parts of a `multipart/*` body. It is a response with this status and `Content-Type`. The parts are
    /// decoded as they arrive.
    #[cfg(feature = "multipart")]
    #[must_use]
    pub fn multipart(status: Option<u16>, body: ByteStream, content_type: &str) -> Self {
        let boundary = crate::codec::boundary_of(content_type).unwrap_or_default();
        Self::with(Inner::Decoding(Box::new(Decoder::new(status, body, State::Multipart { boundary, closed: false }))))
    }
}

/// Each item as it is decoded or produced.
///
/// A `text/event-stream` that reconnects ends only on a `204 No Content` or a response that is not the stream. It
/// also ends after [`ItemStream::max_retries`]. A reconnection that fails is an `Err`. The next poll tries again.
impl<T: DeserializeOwned> Stream for ItemStream<T> {
    type Item = Result<T, ClientError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.get_mut().poll_with(cx, Decoder::poll_limited)
    }
}

impl<T: DeserializeOwned> ItemStream<T> {
    /// Waits for the next item: `None` once the stream has ended. It is the `next` of the `Stream`, with no trait to
    /// import.
    pub async fn recv(&mut self) -> Option<Result<T, ClientError>> {
        std::future::poll_fn(|cx| self.poll_with(cx, Decoder::poll_limited)).await
    }
}

/// The keywords of a sequence as a whole: `minItems`, `maxItems` and `uniqueItems` of its `schema`. A sequence that
/// arrives an item at a time is checked as it arrives: the item past `max` and an item met before are an `Err`, and
/// so is the end of a sequence short of `min`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// `minItems`.
    pub min: Option<u64>,
    /// `maxItems`.
    pub max: Option<u64>,
    /// `uniqueItems`.
    pub unique: bool,
}

/// Returns `items` once they meet `limits`, as one sequence received whole.
///
/// # Errors
/// They do not: a decode error with this status.
#[doc(hidden)]
pub fn limit_items<T: Serialize>(status: Option<u16>, items: Vec<T>, limits: Limits) -> Result<Vec<T>, ClientError> {
    let mut out = vec![];
    crate::checks::check_len(&mut out, &InstanceLocation::Root, items.len(), limits.min, limits.max, "items");
    if limits.unique {
        crate::checks::check_unique(&mut out, &InstanceLocation::Root, &items);
    }
    match out.into_iter().next() {
        Some(v) => Err(limit_error(status, v.message)),
        None => Ok(items),
    }
}

/// Returns the error of a sequence that breaks one of its [`Limits`].
fn limit_error(status: Option<u16>, message: String) -> ClientError {
    decode_err(status, &[], message)
}

/// 16 bytes that stand for an item's canonical JSON, so a long sequence keeps its memory small. Two keyed hashes make a
/// false duplicate as likely as a 128-bit collision.
fn fingerprint(key: &str) -> u128 {
    use std::hash::{Hash, Hasher};
    let half = |salt: u8| {
        let mut hasher = std::hash::DefaultHasher::new();
        (salt, key).hash(&mut hasher);
        u128::from(hasher.finish())
    };
    half(0) << u64::BITS | half(1)
}

/// What a sequence checked against its [`Limits`] has seen so far.
struct Counted<T> {
    limits: Limits,
    count: u64,
    /// The [`fingerprint`] of each item seen: `uniqueItems` only.
    seen: BTreeSet<u128>,
    key: fn(&T) -> Option<String>,
    /// Whether the end short of `min` was reported: once.
    short: bool,
}

impl<T> Counted<T> {
    /// Returns `item` once it keeps the sequence within its limits.
    fn admit(&mut self, status: Option<u16>, item: T) -> Result<T, ClientError> {
        self.count += 1;
        if let Some(max) = self.limits.max.filter(|max| self.count > *max) {
            return Err(limit_error(status, format!("at most {max} items allowed, found more")));
        }
        if self.limits.unique && (self.key)(&item).is_some_and(|k| !self.seen.insert(fingerprint(&k))) {
            return Err(limit_error(status, "items must be unique".to_owned()));
        }
        Ok(item)
    }

    /// Returns the error of a sequence that ended short of `min`, once.
    fn at_end(&mut self, status: Option<u16>) -> Option<ClientError> {
        let min = self.limits.min.filter(|min| self.count < *min && !self.short)?;
        self.short = true;
        Some(limit_error(status, format!("at least {min} items required, found {}", self.count)))
    }
}

/// Decodes the items of a body as its bytes arrive.
pub(crate) struct Decoder<T> {
    status: Option<u16>,
    body: ByteStream,
    /// Bytes received; those before `pos` are records already returned.
    buf: Vec<u8>,
    pos: usize,
    /// Where the search for the next record's end resumes: the bytes from `pos` to here contain none.
    scanned: usize,
    done: bool,
    /// Whether the first bytes were seen (an SSE stream may start with a BOM).
    started: bool,
    /// What its framing alone keeps.
    state: State,
    /// Reads one record as an item: as `T`, or with the text of its library formats checked first.
    item: ReadItem<T>,
    /// The [`Limits`] of the sequence and what it has seen: `None` without any.
    counted: Option<Box<Counted<T>>>,
}

/// Reads one record as an item.
type ReadItem<T> = fn(&Record<'_>) -> Result<T, ClientError>;

/// One record of an arriving body and what decoding it needs.
pub(crate) struct Record<'a> {
    status: Option<u16>,
    framing: Framing,
    /// `Framing::Multipart`: the boundary of the body.
    #[cfg(feature = "multipart")]
    boundary: &'a str,
    bytes: &'a [u8],
}

impl<'a> Record<'a> {
    /// Returns a record with no boundary: one that is not a multipart part.
    const fn new(status: Option<u16>, framing: Framing, bytes: &'a [u8]) -> Self {
        Self {
            status,
            framing,
            #[cfg(feature = "multipart")]
            boundary: "",
            bytes,
        }
    }
}

/// Returns `record` decoded as `U`: `T`, or `T` decoded through `__private::formats`.
fn decode<U: DeserializeOwned>(record: &Record<'_>) -> Result<U, ClientError> {
    let (status, bytes) = (record.status, record.bytes);
    match record.framing {
        Framing::JsonLines | Framing::JsonSeq => crate::codec::json_record(status, bytes),
        Framing::Sse => sse_item(status, &String::from_utf8_lossy(bytes)),
        #[cfg(feature = "multipart")]
        Framing::Multipart => {
            // One part decoded as a one-part body would be. Headers, raw bytes and media types are as in a whole
            // body.
            let b = record.boundary;
            let mut one = format!("--{b}\r\n").into_bytes();
            one.extend_from_slice(bytes);
            one.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
            let ct = format!("multipart/mixed; boundary={b}");
            let items: Vec<U> = crate::codec::mixed_decode(status, &ct, &one, None)?;
            items.into_iter().next().ok_or_else(|| decode_err(status, bytes, "an empty part"))
        }
    }
}

/// Decodes a record as `Validated<T, H>`: the text of each library format in `T` is checked before its library parses
/// it.
fn read_validated<T: DeserializeOwned, H: for<'de> crate::formats::Holds<'de, T>>(
    record: &Record<'_>,
) -> Result<T, ClientError> {
    decode::<crate::formats::Validated<T, H>>(record).map(crate::formats::Validated::into_inner)
}

impl<T: DeserializeOwned> Decoder<T> {
    fn new(status: Option<u16>, body: ByteStream, state: State) -> Self {
        Self {
            status,
            body,
            buf: vec![],
            pos: 0,
            scanned: 0,
            done: false,
            started: false,
            state,
            item: decode::<T>,
            counted: None,
        }
    }

    /// Returns the next item checked against the [`Limits`] of the sequence, and the error of an end short of them.
    fn poll_limited(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>> {
        let next = ready!(self.poll_item(cx));
        let status = self.status;
        let Some(counted) = self.counted.as_mut() else { return Poll::Ready(next) };
        Poll::Ready(match next {
            Some(Ok(item)) => Some(counted.admit(status, item)),
            None => counted.at_end(status).map(Err),
            other @ Some(Err(_)) => other,
        })
    }

    /// Returns the bytes received but not yet returned as items. Also the body still to come.
    fn into_unread(self) -> (Vec<u8>, ByteStream) {
        let Self { mut buf, pos, state, body, .. } = self;
        buf.drain(..pos.min(buf.len()));
        if let State::Lines { frame, at, .. } = state {
            buf.extend_from_slice(frame.get(at..).unwrap_or_default());
        }
        (buf, body)
    }

    /// Returns the next item or `None` once the body has ended.
    fn poll_item(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>> {
        if matches!(self.state, State::Lines { .. }) {
            return self.poll_line(cx);
        }
        loop {
            // A record is decoded where it lies in the buffer. It is never copied out.
            if let Some(at) = self.take_record() {
                if let State::Sse(sse) = &mut self.state {
                    let text = String::from_utf8_lossy(self.buf.get(at.clone()).unwrap_or_default());
                    let (id, retry) = sse_state(&text);
                    if let Some(id) = id {
                        id.clone_into(&mut sse.last_event_id);
                    }
                    if let Some(ms) = retry {
                        sse.retry = Duration::from_millis(ms);
                    }
                    if crate::codec::blank_record(text.as_bytes()) || sse_comment_only(&text) {
                        continue;
                    }
                    return Poll::Ready(Some((self.item)(&self.record(self.buf.get(at).unwrap_or_default()))));
                }
                let record = self.buf.get(at).unwrap_or_default();
                if self.skips(record) {
                    continue;
                }
                return Poll::Ready(Some((self.item)(&self.record(record))));
            }
            if self.done && matches!(self.state, State::Sse(_)) {
                // An event the body ended inside is dropped: the stream broke off before it was whole.
                self.pos = self.buf.len();
                self.scanned = self.pos;
                match ready!(self.poll_reconnect(cx)) {
                    None => return Poll::Ready(None),
                    Some(Ok(())) => continue,
                    Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                }
            }
            if self.done {
                let rest = self.pos.min(self.buf.len())..self.buf.len();
                self.pos = self.buf.len();
                let record = self.buf.get(rest).unwrap_or_default();
                if self.skips(record) {
                    return Poll::Ready(None);
                }
                return Poll::Ready(Some((self.item)(&self.record(record))));
            }
            match ready!(Pin::new(&mut self.body).poll_next(cx)) {
                Some(Ok(chunk)) => {
                    // Returned records are dropped once they are half the buffer: each byte moves at most once.
                    if self.pos > self.buf.len() / 2 {
                        self.buf.drain(..self.pos);
                        self.scanned -= self.pos;
                        self.pos = 0;
                    }
                    self.buf.extend_from_slice(&chunk);
                }
                // A stream that reconnects resumes after a break as after its end.
                Some(Err(_)) if matches!(&self.state, State::Sse(sse) if sse.reconnect.is_some()) => self.done = true,
                Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                None => self.done = true,
            }
        }
    }

    /// Sends the request again after the wait. `None` when the stream may not. `Err` when this attempt failed.
    fn poll_reconnect(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<(), ClientError>>> {
        let State::Sse(sse) = &mut self.state else { return Poll::Ready(None) };
        if sse.connecting.is_none() {
            if sse.max_retries.is_some_and(|max| sse.failures >= max) {
                sse.reconnect = None;
            }
            let Some(again) = sse.reconnect.as_mut() else { return Poll::Ready(None) };
            let wait = crate::transport::sleep(backoff(sse.retry, sse.failures));
            let connect = again.connect(&sse.last_event_id);
            sse.connecting = Some(Box::pin(async move {
                wait.await;
                connect.await
            }));
        }
        let Some(connecting) = sse.connecting.as_mut() else { return Poll::Ready(None) };
        let got = ready!(connecting.as_mut().poll(cx));
        sse.connecting = None;
        Poll::Ready(match got {
            Reconnected::Open(body) => {
                self.body = body;
                self.buf.clear();
                (self.pos, self.scanned, self.done, self.started, sse.failures) = (0, 0, false, false, 0);
                Some(Ok(()))
            }
            Reconnected::Done => {
                sse.reconnect = None;
                None
            }
            Reconnected::Retry(e) => {
                sse.failures += 1;
                Some(Err(e))
            }
            Reconnected::Fatal(e) => {
                sse.reconnect = None;
                Some(Err(e))
            }
        })
    }

    /// Returns the next item of a line framing. It is decoded where it lies in its frame. A line that spans two frames
    /// is joined in `buf` first. Nothing else is copied.
    fn poll_line(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>> {
        let State::Lines { framing, frame, at } = &mut self.state else { return Poll::Ready(None) };
        let framing = *framing;
        // A line carries no item when it is blank.
        let read = |item: ReadItem<T>, status, bytes: &[u8]| {
            (!crate::codec::blank_record(bytes)).then(|| item(&Record::new(status, framing, bytes)))
        };
        loop {
            let rest = frame.get(*at..).unwrap_or_default();
            // JSON Lines ends a record at a line break; `json-seq` at the RS that starts the next one (RFC 7464), so a
            // record may span lines.
            let separator = if framing == Framing::JsonSeq { crate::codec::RECORD_SEPARATOR } else { b'\n' };
            if let Some(end) = memchr::memchr(separator, rest) {
                let line = *at..*at + end;
                *at += end + 1;
                if !self.buf.is_empty() {
                    self.buf.extend_from_slice(frame.get(line.clone()).unwrap_or_default());
                }
                let record =
                    if self.buf.is_empty() { frame.get(line).unwrap_or_default() } else { self.buf.as_slice() };
                let item = read(self.item, self.status, record);
                self.buf.clear();
                match item {
                    Some(item) => return Poll::Ready(Some(item)),
                    None => continue,
                }
            }
            self.buf.extend_from_slice(rest);
            *at = frame.len();
            if self.done {
                let item = read(self.item, self.status, &self.buf);
                self.buf.clear();
                return Poll::Ready(item);
            }
            match ready!(Pin::new(&mut self.body).poll_next(cx)) {
                Some(Ok(next)) => (*frame, *at) = (next, 0),
                Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                None => self.done = true,
            }
        }
    }

    /// Returns a record that carries no item. It is blank or an SSE comment (a heartbeat).
    fn skips(&self, record: &[u8]) -> bool {
        #[cfg(feature = "multipart")]
        if let State::Multipart { closed, .. } = self.state {
            // After the closing delimiter is the epilogue. It carries no part.
            return closed && record.is_empty();
        }
        crate::codec::blank_record(record)
            || (matches!(self.state, State::Sse(_)) && sse_comment_only(&String::from_utf8_lossy(record)))
    }

    /// Returns where the next complete SSE event or multipart part lies in the buffer if it contains one. It counts as
    /// consumed.
    fn take_record(&mut self) -> Option<std::ops::Range<usize>> {
        #[cfg(feature = "multipart")]
        if matches!(self.state, State::Multipart { .. }) {
            return self.take_part();
        }
        if matches!(self.state, State::Sse(_)) && !self.started {
            // The BOM may arrive a byte at a time: decide once it could be whole.
            if self.buf.len() < BOM.len() && !self.done {
                return None;
            }
            self.started = true;
            if self.buf.starts_with(BOM.as_bytes()) {
                self.pos = BOM.len();
                self.scanned = self.pos;
            }
        }
        let pending = self.buf.get(self.pos..)?;
        let from = self.scanned - self.pos;
        let (end, consumed) = match sse_boundary(pending, from, self.done) {
            Ok(found) => found,
            Err(stopped) => {
                self.scanned = self.pos + stopped;
                return None;
            }
        };
        let record = self.pos..self.pos + end;
        self.pos += consumed;
        self.scanned = self.pos;
        Some(record)
    }

    /// Returns the record at `bytes` with what decoding it needs.
    fn record<'a>(&'a self, bytes: &'a [u8]) -> Record<'a> {
        match &self.state {
            #[cfg(feature = "multipart")]
            State::Multipart { boundary, .. } => {
                Record { status: self.status, framing: Framing::Multipart, boundary, bytes }
            }
            state => Record::new(self.status, state.framing(), bytes),
        }
    }

    /// Returns the next whole part with its headers and body between two delimiter lines. The preamble before the first
    /// delimiter and the epilogue after the closing one are skipped.
    #[cfg(feature = "multipart")]
    fn take_part(&mut self) -> Option<std::ops::Range<usize>> {
        let State::Multipart { boundary, closed } = &mut self.state else { return None };
        if *closed {
            self.pos = self.buf.len();
            self.scanned = self.pos;
            return None;
        }
        let delimiter = format!("--{boundary}");
        let pending = self.buf.get(self.pos..)?;
        if !self.started {
            // The first delimiter line. It is at the start or after the preamble.
            let at = find(pending, delimiter.as_bytes())?;
            let eol = find(&pending[at..], b"\n")?;
            self.pos += at + eol + 1;
            self.started = true;
            self.scanned = self.pos;
            return self.take_part();
        }
        // Search the bytes that came since the last miss only, and the end of the ones before that a delimiter may
        // start in.
        let needle = format!("\r\n{delimiter}");
        let from = self.scanned.max(self.pos) - self.pos;
        let Some(next) = pending.get(from..).and_then(|p| find(p, needle.as_bytes())).map(|at| from + at) else {
            self.scanned = (self.buf.len() + 1).saturating_sub(needle.len()).max(self.pos);
            return None;
        };
        let after = next + 2 + delimiter.len();
        let rest = pending.get(after..)?;
        // The delimiter line must be whole. `--` closes the body. Otherwise a line break opens the next part.
        if rest.len() < 2 && !self.done {
            return None;
        }
        let record = self.pos..self.pos + next;
        if rest.starts_with(b"--") {
            if let State::Multipart { closed, .. } = &mut self.state {
                *closed = true;
            }
            self.pos = self.buf.len();
        } else {
            let eol = find(rest, b"\n")?;
            self.pos += after + eol + 1;
        }
        self.scanned = self.pos;
        Some(record)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::time::Duration;

    use futures_util::StreamExt;

    use super::{Framing, Held, ItemStream, Items, backoff};
    use crate::{Body, ByteStream, Bytes};

    /// A long item costs `uniqueItems` 16 bytes, and two items match only when their canonical JSON does.
    #[test]
    fn an_item_is_remembered_by_a_fixed_size_fingerprint() {
        let long = "x".repeat(1 << 20);
        assert_eq!(super::fingerprint(&long), super::fingerprint(&long.clone()));
        assert_ne!(super::fingerprint(&long), super::fingerprint("x"));
        assert_eq!(size_of_val(&super::fingerprint(&long)), 16);
    }

    /// What a producer sends streams in order. Dropping the body drops the producer, which stops sending.
    #[test]
    fn a_producer_sends_its_items_and_stops_with_the_body() {
        let items: Items<u32> = Items::produce(|out| async move {
            for n in 1..=3 {
                out.send(n).await;
            }
        });
        let Items(Held::Stream(stream)) = items else { panic!("not a stream") };
        let sent: Vec<u32> = crate::block_on(stream.map(Result::unwrap).collect());
        assert_eq!(sent, [1, 2, 3]);

        let alive = Arc::new(0);
        let held = Arc::clone(&alive);
        let endless: Items<u32> = Items::produce(|out| async move {
            loop {
                out.send(*held).await;
            }
        });
        let Items(Held::Stream(mut stream)) = endless else { panic!("not a stream") };
        assert_eq!(crate::block_on(stream.next()).map(Result::unwrap), Some(0));
        drop(stream);
        assert_eq!(Arc::strong_count(&alive), 1, "the producer outlived the body");
    }

    #[test]
    fn the_wait_doubles_up_to_a_minute_or_the_retry() {
        let s = Duration::from_secs;
        let waits: Vec<Duration> = (0..8).map(|f| backoff(s(1), f)).collect();
        assert_eq!(waits, [s(1), s(2), s(4), s(8), s(16), s(32), s(60), s(60)]);
        assert_eq!(backoff(s(90), 3), s(90), "a longer retry is the cap");
    }

    fn body(text: &'static str) -> ByteStream {
        ByteStream::chunks(futures_util::stream::iter([Ok(Bytes::from_static(text.as_bytes()))]), None)
    }

    /// A streamed event has the formats of its item checked as a buffered one has.
    #[test]
    fn a_streamed_event_has_its_formats_checked() {
        let stream = body("data: \"not-a-date\"\n\n");
        let items = Items::<String>::received_validated::<crate::formats::Text<crate::formats::format::Date>>(
            b"",
            &stream,
            Framing::Sse,
        );
        let Ok(Items(Held::Stream(mut items))) = items else { panic!("a stream") };
        assert!(crate::block_on(items.next()).is_some_and(|i| i.is_err()));
    }

    /// A `json-seq` record may span lines: streamed in any pieces it decodes as the whole body does.
    #[test]
    fn a_streamed_json_seq_record_spans_lines() {
        let text = "\u{1e}{\n  \"a\": 1\n}\n\u{1e}{\"a\":2}\n";
        let whole: Vec<serde_json::Value> = crate::codec::json_seq_decode(None, text.as_bytes()).unwrap();
        for size in [1, 7, 1024] {
            let pieces: Vec<_> = text.as_bytes().chunks(size).map(|p| Ok(Bytes::copy_from_slice(p))).collect();
            let body = ByteStream::chunks(futures_util::stream::iter(pieces), None);
            let items: Vec<_> =
                crate::block_on(ItemStream::<serde_json::Value>::new(None, body, Framing::JsonSeq).collect());
            let items: Vec<serde_json::Value> = items.into_iter().map(Result::unwrap).collect();
            assert_eq!(items, whole, "pieces of {size}");
        }
    }

    #[test]
    fn items_are_equal_by_list_or_by_stream() {
        assert_eq!(Items(Held::List(vec![1])), Items(Held::List(vec![1])));
        assert_ne!(Items(Held::List(vec![1])), Items(Held::List(vec![2])));
        let stream: ItemStream<i32> = ItemStream::new(Some(200), body("1\n"), Framing::JsonLines);
        let other: ItemStream<i32> = ItemStream::new(Some(200), body("1\n"), Framing::JsonLines);
        assert_eq!(Items(Held::Stream(stream.clone())), Items(Held::Stream(stream.clone())));
        assert_ne!(Items(Held::Stream(stream.clone())), Items(Held::Stream(other)));
        assert_ne!(Items(Held::Stream(stream)), Items(Held::List(vec![1])));
    }

    /// Asking a decoding stream for the items of your code gives nothing and leaves the stream as it was.
    #[test]
    fn a_decoding_stream_is_no_feed_and_still_reads() {
        let mut stream: ItemStream<i32> = ItemStream::new(Some(200), body("1\n2\n"), Framing::JsonLines);
        assert!(stream.take_feed().is_none());
        let got: Vec<i32> = crate::block_on(stream.by_ref().map(Result::unwrap).collect());
        assert_eq!(got, [1, 2]);
    }

    /// An event stream with nothing to send sends a comment after each quiet `heartbeat`.
    #[test]
    fn an_idle_event_stream_beats() {
        let idle = Items::<u8>::events(futures_util::stream::pending()).heartbeat(Duration::from_millis(10));
        let mut body = idle.into_body(Framing::Sse).unwrap().into_stream();
        let first = body.next();
        let late = crate::transport::sleep(Duration::from_secs(1));
        let first = match crate::block_on(futures_util::future::select(first, std::pin::pin!(late))) {
            futures_util::future::Either::Left((chunk, _)) => chunk,
            futures_util::future::Either::Right(_) => None,
        };
        assert!(first.is_some_and(|chunk| chunk.is_ok_and(|c| c.starts_with(b":"))), "no comment within 1 s");
    }

    #[test]
    fn a_list_is_in_memory() {
        assert_eq!(Items(Held::List(vec![1])).into_list(), Some(vec![1]));
    }

    /// A `retry` or a comment exists only in `text/event-stream`. Other framings write nothing for it.
    #[test]
    fn retry_and_comments_are_written_only_as_events() {
        let framed = |record: &super::Sse<i32>, framing| {
            let mut out = vec![];
            super::frame_record(record, framing, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let retry = super::Sse::Retry(Duration::from_millis(1500));
        let comment = super::Sse::Comment("hi".to_owned());
        assert_eq!(framed(&retry, Framing::Sse), "retry: 1500\n\n");
        assert_eq!(framed(&comment, Framing::Sse), ": hi\n\n");
        assert_eq!(
            (framed(&retry, Framing::JsonLines), framed(&comment, Framing::JsonSeq)),
            (String::new(), String::new())
        );
    }

    #[test]
    fn a_request_with_a_streamed_body_cannot_be_sent_again() {
        let mut req = crate::message::new_request("POST", "/a".to_owned(), vec![]).unwrap();
        *req.body_mut() = Body::from("x");
        assert_eq!(super::resendable(&req).map(|again| again.body().bytes().to_vec()), Some(b"x".to_vec()));
        *req.body_mut() = Body::from(body("x"));
        assert!(super::resendable(&req).is_none());
    }

    /// A decoding stream sent on as a body sends what it has not yet returned: the records that arrived after the one
    /// that it returned, the rest of a record that arrived in part, then the body still to come.
    #[test]
    fn a_stream_sent_on_sends_what_it_did_not_return() {
        let pieces = ["data: 1\n\ndata: 2\n\ndata", ": 3\n\n"].map(|p| Ok(Bytes::from_static(p.as_bytes())));
        let mut stream: ItemStream<i32> =
            ItemStream::new(Some(200), ByteStream::chunks(futures_util::stream::iter(pieces), None), Framing::Sse);
        assert_eq!(crate::block_on(stream.next()).map(Result::unwrap), Some(1));
        let body = Items(Held::Stream(stream)).into_body(Framing::Sse).unwrap();
        assert_eq!(crate::block_on(body.collect()).unwrap(), &b"data: 2\n\ndata: 3\n\n"[..]);
    }

    /// A sequence that arrives an item at a time: the item past `max` and a repeated one are errors, and so is an end
    /// short of `min`, once.
    #[test]
    fn a_counted_sequence_checks_each_item_and_its_end() {
        let limits = super::Limits { min: Some(3), max: Some(3), unique: true };
        let mut counted = super::Counted {
            limits,
            count: 0,
            seen: BTreeSet::default(),
            key: |n: &u32| Some(n.to_string()),
            short: false,
        };
        assert!(counted.admit(None, 1).is_ok() && counted.admit(None, 2).is_ok());
        assert_eq!(counted.at_end(None).map(|e| e.to_string().contains("at least 3 items")), Some(true));
        assert!(counted.at_end(None).is_none(), "once");
        assert!(counted.admit(None, 1).unwrap_err().to_string().contains("unique"));
        assert!(counted.admit(None, 4).unwrap_err().to_string().contains("at most 3"));
    }
}
