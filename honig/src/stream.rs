//! Bodies that arrive or leave a piece at a time.

use std::borrow::Cow;

use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};

use futures_core::Stream;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::checks::InstanceLocation;
use crate::message::Message;
use crate::source::{Blob, BodySource, ByteStream, Feed, Sse, drive, put_slot};
use crate::text::decode_err;

use crate::codec::event_stream::{push_field, push_text, text_lines};
use crate::{Body, ClientError, codec::json_seq_encode, codec::jsonl_encode, codec::sse_encode};

mod item_stream;
pub use item_stream::{Connecting, ItemStream, Reconnect, Reconnected, resendable};
use item_stream::{Inner, KEEP_ALIVE};
use std::collections::BTreeSet;
use std::time::Duration;

/// What a generated method that streams returns: `<op>` for a sequence, `<op>_stream` for a binary body or for a
/// sequence that the operation also declares as a whole body.
///
/// A success status gives the body as it arrives. Any other status that the description declares gives the
/// `Response` of the operation, decoded whole. A status that the description does not declare is
/// `ClientError::UnexpectedStatus`.
#[derive(Debug)]
pub enum Streamed<S, R> {
    /// A success status: the body's chunks or items as they arrive.
    Stream(S),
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
pub struct Items<T>(Repr<T>);

/// Where the items of [`Items`] are.
#[derive(Debug, Clone)]
enum Repr<T> {
    /// Every item in memory.
    List(Vec<T>),
    /// Items still to come.
    Stream(ItemStream<T>),
    /// Items and comments that your code produces while the response is sent. A `text/event-stream` writes a comment
    /// as `: text` and clients skip it. This is a keep-alive on an idle stream. Other framings drop it.
    Events(ItemStream<Sse<T>>),
}

impl<T> Items<T> {
    /// Returns the items that `items` produces while the body is sent.
    pub fn stream<S: Stream<Item = T> + Send + 'static>(items: S) -> Self {
        Self(Repr::Stream(ItemStream::produced(Box::pin(items))))
    }

    /// Returns the items that `producer` sends while the body is sent: `out.send(item).await` sends one. The producer
    /// runs as the body is polled, so it needs no runtime to spawn it. When the client leaves, the body is dropped and
    /// the producer with it.
    pub fn produce<F, Fut>(producer: F) -> Self
    where
        T: Send + 'static,
        F: FnOnce(Sender<T>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::stream(Produced::new(producer))
    }

    /// Returns the records that `records` produces while the response is sent: items, events with an `id`, comments and
    /// `retry` fields. An empty comment goes out after each quiet 15 seconds: see [`Items::keep_alive`].
    pub fn events<S: Stream<Item = Sse<T>> + Send + 'static>(records: S) -> Self {
        Self(Repr::Events(ItemStream::with(Inner::Produced { feed: Box::pin(records), keep_alive: Some(KEEP_ALIVE) })))
    }

    /// Returns the items if they are in memory.
    pub fn into_list(self) -> Option<Vec<T>> {
        match self.0 {
            Repr::List(v) => Some(v),
            Repr::Stream(_) | Repr::Events(_) => None,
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
    pub fn keep_alive(self, every: Duration) -> Self {
        self.set_keep_alive(Some(every))
    }

    /// Sends no comment on a quiet stream.
    #[must_use]
    pub fn no_keep_alive(self) -> Self {
        self.set_keep_alive(None)
    }

    fn set_keep_alive(self, every: Option<Duration>) -> Self {
        if let Repr::Events(records) = &self.0 {
            records.keep_alive(|keep_alive| *keep_alive = every);
        }
        self
    }

    /// Returns `Events` with `f` around the stream that produces them. Other items stay as they are.
    fn map_events(self, f: impl FnOnce(Feed<Sse<T>>) -> Feed<Sse<T>>) -> Self {
        Self(match self.0 {
            Repr::Events(records) => match records.take_inner() {
                Some(Inner::Produced { feed, keep_alive }) => {
                    Repr::Events(ItemStream::with(Inner::Produced { feed: f(feed), keep_alive }))
                }
                other => {
                    if let Some(inner) = other {
                        put_slot(&records.0, inner);
                    }
                    Repr::Events(records)
                }
            },
            other @ (Repr::List(_) | Repr::Stream(_)) => other,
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
        if let Repr::List(v) = this {
            let items = futures_util::stream::iter(std::mem::take(v));
            *this = Repr::Stream(ItemStream::produced(Box::pin(items)));
        }
        match this {
            Repr::List(_) => Poll::Ready(None),
            Repr::Stream(items) => Pin::new(items).poll_next(cx),
            Repr::Events(records) => loop {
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
    /// Waits for the next item, as [`ItemStream::recv`] does.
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
        if let Repr::List(v) = self.0 {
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
    pub(crate) fn into_body(self, framing: Framing) -> Result<Body, ClientError> {
        let items = match self.0 {
            Repr::List(v) => {
                let body = match framing {
                    Framing::JsonLines => jsonl_encode(&v)?,
                    Framing::JsonSeq => json_seq_encode(&v)?,
                    Framing::Sse => sse_encode(&v)?,
                    #[cfg(feature = "base64")]
                    Framing::Multipart => return Err(not_encoded()),
                };
                return Ok(Body::new(body));
            }
            Repr::Events(records) => {
                let beat = records.keep_alive(|keep_alive| *keep_alive).flatten();
                let stream = records.take_feed().map(|feed| match beat {
                    Some(every) => Box::pin(crate::transport::keep_alive(feed, every, || Sse::Comment(String::new()))),
                    None => feed,
                });
                let stream = stream.map(|s| ByteStream::new(Framed::new(s, framing, frame_record::<T>)));
                return Ok(Body::stream(stream.unwrap_or_default()));
            }
            Repr::Stream(items) => items,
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
    #[doc(hidden)]
    pub fn from_request(body: &[u8], stream: &ByteStream, framing: Framing) -> Result<Self, ClientError> {
        if let Some(source) = stream.take_source() {
            return Ok(Self(Repr::Stream(ItemStream::new(REQUEST, ByteStream::pinned(source), framing))));
        }
        decode_whole(body, framing).map(|v| Self(Repr::List(v)))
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
            Repr::List(items) => Repr::List(limit_items(REQUEST, items, limits)?),
            Repr::Stream(items) => Repr::Stream(items.limited(limits)),
            // Items that your code produces are not checked.
            events @ Repr::Events(_) => events,
        }))
    }

    /// Returns [`Items::from_request`] with the text of the library formats of each item checked first, as `H` says
    /// (`__private::formats`).
    ///
    /// # Errors
    /// `body` does not decode.
    #[doc(hidden)]
    pub fn from_request_validated<H: for<'de> crate::formats::Holds<'de, T>>(
        body: &[u8],
        stream: &ByteStream,
        framing: Framing,
    ) -> Result<Self, ClientError> {
        type Validated<T, H> = crate::formats::Validated<T, H>;
        if let Some(source) = stream.take_source() {
            let items = ItemStream::new(REQUEST, ByteStream::pinned(source), framing).validated::<H>();
            return Ok(Self(Repr::Stream(items)));
        }
        let items: Vec<Validated<T, H>> = decode_whole(body, framing)?;
        Ok(Self(Repr::List(items.into_iter().map(Validated::into_inner).collect())))
    }
}

/// Decodes a whole request body in `framing`.
fn decode_whole<T: DeserializeOwned>(body: &[u8], framing: Framing) -> Result<Vec<T>, ClientError> {
    match framing {
        Framing::JsonLines => crate::codec::jsonl_decode(REQUEST, body),
        Framing::JsonSeq => crate::codec::json_seq_decode(REQUEST, body),
        Framing::Sse => crate::codec::sse_decode(REQUEST, body),
        #[cfg(feature = "base64")]
        Framing::Multipart => Err(not_encoded()),
    }
}

/// The status a request body decodes with: there is no response yet.
const REQUEST: Option<u16> = None;

/// What the producer of [`Items::produce`] sends its items to.
#[derive(Debug)]
pub struct Sender<T>(Arc<Mutex<Option<T>>>);

impl<T> Sender<T> {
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
        F: FnOnce(Sender<T>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(None));
        Self { producer: Some(Box::pin(producer(Sender(Arc::clone(&slot))))), slot }
    }

    fn take(&self) -> Option<T> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl<T> Stream for Produced<T> {
    type Item = T;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let this = self.get_mut();
        if this.producer.is_none() {
            return Poll::Ready(None);
        }
        let done = drive(&mut this.producer, cx);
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
        Self(Repr::List(v))
    }
}

impl<T: PartialEq> PartialEq for Items<T> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::List(a), Repr::List(b)) => a == b,
            (Repr::Stream(a), Repr::Stream(b)) => a.same(b),
            (Repr::Events(a), Repr::Events(b)) => a.same(b),
            (Repr::List(_) | Repr::Stream(_) | Repr::Events(_), _) => false,
        }
    }
}

impl<T: Eq> Eq for Items<T> {}

/// Returns the error of a multipart body to encode: `Framing::Multipart` only decodes. A server returns a multipart
/// body whole from a list.
#[cfg(feature = "base64")]
fn not_encoded() -> ClientError {
    ClientError::Encode("a multipart body is written whole, not item by item".to_owned())
}

/// Appends one item in a framing to `out`.
fn frame_one<T: Serialize>(item: &T, framing: Framing, out: &mut Vec<u8>) -> Result<(), ClientError> {
    match framing {
        Framing::JsonLines => crate::codec::jsonl_write(out, item),
        Framing::JsonSeq => crate::codec::json_seq_write(out, item),
        Framing::Sse => crate::codec::sse_write(out, item),
        #[cfg(feature = "base64")]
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
                    push_field(out, key, value)?;
                }
            }
            frame_one(item, framing, out)
        }
        Sse::Item(item) | Sse::Event { item, .. } => frame_one(item, framing, out),
        Sse::Retry(wait) if framing == Framing::Sse => {
            push_text(out, &["retry: ", &wait.as_millis().to_string(), "\n\n"]);
            Ok(())
        }
        Sse::Comment(text) if framing == Framing::Sse => {
            for line in text_lines(text) {
                push_text(out, &[": ", line, "\n"]);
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
    let media: Cow<'static, str> = match blob.media_type() {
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
    #[cfg(feature = "base64")]
    Multipart,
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
pub fn limit_items<T: Serialize, S: crate::text::DecodeSide>(
    side: S,
    items: Vec<T>,
    limits: Limits,
) -> Result<Vec<T>, S::Error> {
    let mut out = vec![];
    crate::checks::check_len(
        &mut out,
        &InstanceLocation::Root,
        items.len(),
        limits.min,
        limits.max,
        crate::checks::Counted::Items,
    );
    if limits.unique {
        crate::checks::check_unique(&mut out, &InstanceLocation::Root, &items);
    }
    match out.into_iter().next() {
        Some(v) => Err(side.fail(crate::text::DecodeError::invalid(&[], v.message))),
        None => Ok(items),
    }
}

/// Returns the error of a sequence that breaks one of its [`Limits`].
fn limit_error(status: Option<u16>, message: String) -> ClientError {
    decode_err(status, &[], message)
}

/// What a sequence checked against its [`Limits`] has seen so far.
struct Counted<T> {
    limits: Limits,
    count: u64,
    /// The fingerprint of each item seen: `uniqueItems` only.
    seen: BTreeSet<u128>,
    key: fn(&T) -> Option<u128>,
    /// Whether the end short of `min` was reported: once.
    short: bool,
}

impl<T> Counted<T> {
    /// Returns `item` once it keeps the sequence within its limits.
    fn count(&mut self, status: Option<u16>, item: T) -> Result<T, ClientError> {
        self.count += 1;
        if let Some(max) = self.limits.max.filter(|max| self.count > *max) {
            return Err(limit_error(status, format!("at most {max} items allowed, found more")));
        }
        if self.limits.unique && (self.key)(&item).is_some_and(|k| !self.seen.insert(k)) {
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::time::Duration;

    use futures_util::StreamExt;

    use super::{Framing, ItemStream, Items, Repr};
    use crate::{Body, ByteStream, Bytes};

    /// A long item costs `uniqueItems` 16 bytes, and two items match only when their canonical JSON does.
    #[test]
    fn an_item_is_remembered_by_a_fixed_size_fingerprint() {
        let print = crate::checks::unique_fingerprint::<serde_json::Value>;
        let long = serde_json::Value::String("x".repeat(1 << 20));
        assert_eq!(print(&long), print(&long.clone()));
        assert_ne!(print(&long), print(&serde_json::json!("x")));
        assert_eq!(print(&serde_json::json!({"a": 1, "b": [2.0]})), print(&serde_json::json!({"b": [2], "a": 1.0})));
        assert_eq!(size_of_val(&print(&long)), size_of::<Option<u128>>());
    }

    /// What a producer sends streams in order. Dropping the body drops the producer, which stops sending.
    #[test]
    fn a_producer_sends_its_items_and_stops_with_the_body() {
        let items: Items<u32> = Items::produce(|out| async move {
            for n in 1..=3 {
                out.send(n).await;
            }
        });
        let Items(Repr::Stream(stream)) = items else { panic!("not a stream") };
        let sent: Vec<u32> = crate::block_on(stream.map(Result::unwrap).collect());
        assert_eq!(sent, [1, 2, 3]);

        let alive = Arc::new(0);
        let held = Arc::clone(&alive);
        let endless: Items<u32> = Items::produce(|out| async move {
            loop {
                out.send(*held).await;
            }
        });
        let Items(Repr::Stream(mut stream)) = endless else { panic!("not a stream") };
        assert_eq!(crate::block_on(stream.next()).map(Result::unwrap), Some(0));
        drop(stream);
        assert_eq!(Arc::strong_count(&alive), 1, "the producer outlived the body");
    }

    fn body(text: &'static str) -> ByteStream {
        ByteStream::chunks(futures_util::stream::iter([Ok(Bytes::from_static(text.as_bytes()))]), None)
    }

    /// A streamed event has the formats of its item checked as a buffered one has.
    #[test]
    fn a_streamed_event_has_its_formats_checked() {
        let stream = body("data: \"not-a-date\"\n\n");
        let items = Items::<String>::from_request_validated::<crate::formats::Text<crate::formats::format::Date>>(
            b"",
            &stream,
            Framing::Sse,
        );
        let Ok(Items(Repr::Stream(mut items))) = items else { panic!("a stream") };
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
        assert_eq!(Items(Repr::List(vec![1])), Items(Repr::List(vec![1])));
        assert_ne!(Items(Repr::List(vec![1])), Items(Repr::List(vec![2])));
        let stream: ItemStream<i32> = ItemStream::new(Some(200), body("1\n"), Framing::JsonLines);
        let other: ItemStream<i32> = ItemStream::new(Some(200), body("1\n"), Framing::JsonLines);
        assert_eq!(Items(Repr::Stream(stream.clone())), Items(Repr::Stream(stream.clone())));
        assert_ne!(Items(Repr::Stream(stream.clone())), Items(Repr::Stream(other)));
        assert_ne!(Items(Repr::Stream(stream)), Items(Repr::List(vec![1])));
    }

    /// Asking a decoding stream for the items of your code gives nothing and leaves the stream as it was.
    #[test]
    fn a_decoding_stream_is_no_feed_and_still_reads() {
        let mut stream: ItemStream<i32> = ItemStream::new(Some(200), body("1\n2\n"), Framing::JsonLines);
        assert!(stream.take_feed().is_none());
        let got: Vec<i32> = crate::block_on(stream.by_ref().map(Result::unwrap).collect());
        assert_eq!(got, [1, 2]);
    }

    /// An event stream with nothing to send sends a comment after each quiet `keep_alive`.
    #[test]
    fn an_idle_event_stream_beats() {
        let idle = Items::<u8>::events(futures_util::stream::pending()).keep_alive(Duration::from_millis(10));
        let mut body = idle.into_body(Framing::Sse).unwrap().into_stream();
        let first = body.next();
        let late = crate::transport::sleep(Duration::from_secs(1));
        let first = match crate::block_on(futures_util::future::select(first, std::pin::pin!(late))) {
            futures_util::future::Either::Left((chunk, _)) => chunk,
            futures_util::future::Either::Right(_) => None,
        };
        assert!(first.is_some_and(|chunk| chunk.is_ok_and(|c| c.starts_with(b":"))), "no comment within 1 s");
    }

    /// An event stream after `no_keep_alive` sends nothing while no record comes.
    #[test]
    fn an_idle_event_stream_without_keep_alive_stays_quiet() {
        let idle = Items::<u8>::events(futures_util::stream::pending()).keep_alive(Duration::from_millis(10));
        let mut body = idle.no_keep_alive().into_body(Framing::Sse).unwrap().into_stream();
        let waited = std::pin::pin!(crate::transport::sleep(Duration::from_millis(100)));
        let quiet = crate::block_on(futures_util::future::select(body.next(), waited));
        assert!(matches!(quiet, futures_util::future::Either::Right(_)), "a comment within 100 ms");
    }

    #[test]
    fn a_list_is_in_memory() {
        assert_eq!(Items(Repr::List(vec![1])).into_list(), Some(vec![1]));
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
        let event = super::Sse::Event { id: Some("1".to_owned()), event: Some("tick".to_owned()), item: 5 };
        assert_eq!(framed(&event, Framing::Sse), "id: 1\nevent: tick\ndata: 5\n\n");
        assert_eq!(framed(&event, Framing::JsonLines), "5\n");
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
        let body = Items(Repr::Stream(stream)).into_body(Framing::Sse).unwrap();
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
            key: |n: &u32| Some(u128::from(*n)),
            short: false,
        };
        assert!(counted.count(None, 1).is_ok() && counted.count(None, 2).is_ok());
        assert_eq!(counted.at_end(None).map(|e| e.to_string().contains("at least 3 items")), Some(true));
        assert!(counted.at_end(None).is_none(), "once");
        assert!(counted.count(None, 1).unwrap_err().to_string().contains("unique"));
        assert!(counted.count(None, 4).unwrap_err().to_string().contains("at most 3"));
    }

    fn pieces(pieces: &[&'static str]) -> ByteStream {
        let pieces: Vec<_> = pieces.iter().map(|p| Ok(Bytes::from_static(p.as_bytes()))).collect();
        ByteStream::chunks(futures_util::stream::iter(pieces), None)
    }

    fn read<T: serde::de::DeserializeOwned>(stream: ItemStream<T>) -> Vec<Result<T, crate::ClientError>> {
        crate::block_on(stream.take(8).collect())
    }

    /// The status of a stream is the status of its response, and none without one.
    #[test]
    fn a_stream_has_the_status_of_its_response() {
        let status = |status| ItemStream::<i32>::new(status, body("1\n"), Framing::JsonLines).status();
        assert_eq!(status(Some(201)), Some(http::StatusCode::CREATED));
        assert_eq!(status(None), None);
    }

    /// An event of exactly `max_item_bytes` is read. One byte more is too large.
    #[test]
    fn an_event_may_have_max_item_bytes() {
        let read = |limit| read(ItemStream::<i32>::new(None, body("data: 1\n\n"), Framing::Sse).max_item_bytes(limit));
        assert_eq!(read(9).into_iter().map(Result::unwrap).collect::<Vec<_>>(), [1]);
        assert!(matches!(read(8).as_slice(), [Err(crate::ClientError::TooLarge(8))]));
    }

    /// A line that arrives in pieces is too large once its bytes so far pass `max_item_bytes`.
    #[test]
    fn a_line_in_pieces_is_too_large_past_max_item_bytes() {
        let stream = ItemStream::<i32>::new(None, pieces(&["1234", "56\n"]), Framing::JsonLines).max_item_bytes(2);
        assert!(matches!(read(stream).first(), Some(Err(crate::ClientError::TooLarge(2)))));
    }

    /// A line in pieces of exactly `max_item_bytes` is read.
    #[test]
    fn a_line_in_pieces_may_have_max_item_bytes() {
        let stream = ItemStream::<i32>::new(None, pieces(&["123", "\n"]), Framing::JsonLines).max_item_bytes(3);
        assert_eq!(read(stream).into_iter().map(Result::unwrap).collect::<Vec<_>>(), [123]);
    }

    /// Parts that arrive in pieces of each size decode as the whole body does, with a preamble or without one.
    #[cfg(feature = "base64")]
    #[test]
    fn multipart_parts_in_pieces_of_each_size_decode() {
        let parts =
            "Content-Type: application/json\r\n\r\n1\r\n--b\r\nContent-Type: application/json\r\n\r\n2\r\n--b--\r\n";
        let bare = "--b\r\n\r\n1\r\n--b\r\n\r\n2\r\n--b--\r\n".to_owned();
        for text in [format!("--b\r\n{parts}"), format!("the preamble\r\n--b\r\n{parts}"), bare] {
            for size in 1..=text.len() {
                let pieces: Vec<_> = text.as_bytes().chunks(size).map(|p| Ok(Bytes::copy_from_slice(p))).collect();
                let body = ByteStream::chunks(futures_util::stream::iter(pieces), None);
                let items = read(ItemStream::<i32>::multipart(None, body, "multipart/mixed; boundary=b"));
                assert_eq!(
                    items.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
                    [1, 2],
                    "pieces of {size}: {text:?}"
                );
            }
        }
    }

    #[cfg(feature = "base64")]
    #[test]
    fn multipart_without_parts_is_empty() {
        for text in ["--b--", "--b--\r\n", "preamble\r\n--b--\r\nepilogue"] {
            let items = read(ItemStream::<i32>::multipart(Some(200), body(text), "multipart/mixed; boundary=b"));
            assert!(items.is_empty(), "{text:?}: {items:?}");
        }
    }

    /// A part without a delimiter after it may be cut short: it is no item.
    #[cfg(feature = "base64")]
    #[test]
    fn multipart_that_breaks_off_ends_after_one_error() {
        for text in ["", "--b\r\n\r\n1", "--b\r\n\r\n1\r\n--b\r\n", "--b\r\n\r\n1\r\n--b\r\n\r\n2"] {
            let items = read(ItemStream::<i32>::multipart(Some(200), body(text), "multipart/mixed; boundary=b"));
            let (last, whole) = items.split_last().unwrap();
            assert!(matches!(last, Err(crate::ClientError::Decode { .. })), "{text:?}: {last:?}");
            assert!(whole.iter().all(|item| matches!(item, Ok(1))), "{text:?}: {whole:?}");
        }
    }

    /// Any line that starts with `--` would end a part of a response whose boundary is missing or invalid.
    #[cfg(feature = "base64")]
    #[test]
    fn multipart_without_a_valid_boundary_is_one_error() {
        for content_type in ["multipart/mixed", "multipart/mixed; boundary=a@b"] {
            let body = body("--a@b\r\n\r\n1\r\n--a@b\r\n\r\n2\r\n--a@b--\r\n");
            let items = read(ItemStream::<i32>::multipart(Some(200), body, content_type));
            assert!(matches!(items[..], [Err(crate::ClientError::Decode { .. })]), "{content_type}: {items:?}");
        }
    }

    /// Parts that arrive a byte at a time, after delimiter lines with transport padding (RFC 2046 section 5.1.1),
    /// decode as the whole body does.
    #[cfg(feature = "base64")]
    #[test]
    fn multipart_parts_in_pieces_decode_after_padded_delimiters() {
        let text = concat!(
            "preamble\r\n--b  \r\nContent-Type: application/json\r\n\r\n1\r\n",
            "--b \t\r\nContent-Type: application/json\r\n\r\n2\r\n--b--\r\n"
        );
        for size in [1, 1024] {
            let pieces: Vec<_> = text.as_bytes().chunks(size).map(|p| Ok(Bytes::copy_from_slice(p))).collect();
            let body = ByteStream::chunks(futures_util::stream::iter(pieces), None);
            let items = read(ItemStream::<i32>::multipart(None, body, "multipart/mixed; boundary=b"));
            assert_eq!(items.into_iter().map(Result::unwrap).collect::<Vec<_>>(), [1, 2], "pieces of {size}");
        }
    }
}
