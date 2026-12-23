//! A sequence that arrives an item at a time: it decodes each frame, reconnects an event stream and counts items.

use std::collections::BTreeSet;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Counted, Framing, Limits};
use crate::source::{ByteStream, Feed, Slot, put_slot, take_slot};
#[cfg(feature = "base64")]
use crate::text::{DecodeError, DecodeSide};
use crate::transport::BoxFuture;
use crate::{ClientError, Request};

mod decoder;
mod state;

use decoder::{Decoder, read_validated};
use state::State;

/// How long an event stream waits before it reconnects. This applies until the server sends a `retry` field.
const RETRY: Duration = Duration::from_secs(3);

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
pub type Connecting = BoxFuture<'static, Reconnected>;

/// Sends the request of an event stream again.
pub trait Reconnect: crate::transport::MaybeSend {
    /// Returns the request again with `Last-Event-ID` when `last_event_id` is not empty. An answer that is not the
    /// stream is read up to `limit` bytes.
    fn connect(&mut self, last_event_id: &str, limit: usize) -> Connecting;
}

/// Returns the request that a generated method that streams sent. A reconnection uses it. `None` when its body was streamed
/// because that cannot be sent twice.
pub fn resendable(req: &Request) -> Option<Request> {
    (!req.body().is_streamed()).then(|| crate::message::copy_request(req))
}

/// Items of a sequential body that arrive or leave one at a time.
///
/// It is a [`ByteStream`] of items: it has the same sources, and its clones share it the same way.
/// Read them one at a time with [`ItemStream::recv`].
///
/// An arriving item is decoded where it lies as bytes arrive. A `text/event-stream` keeps the last event ID and
/// reconnection time of the stream from every block that it parses. The WHATWG `EventSource` does the same. A stream
/// that a generated method returns also reconnects.
///
/// An item that does not decode is an `Err`, and the items after it still arrive. The `minItems`, `maxItems` and
/// `uniqueItems` of the sequence apply as items arrive: an item past `maxItems`, an item that already arrived under
/// `uniqueItems` and an end before `minItems` are each an `Err`.
#[cfg_attr(feature = "client", doc = "See [`ItemStream::reconnecting`].")]
pub struct ItemStream<T>(pub(super) Slot<Inner<T>>);

/// Reads the next item of an arriving body.
type Decode<T> = fn(&mut Decoder<T>, &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>>;

/// What an [`ItemStream`] pulls from.
pub(crate) enum Inner<T> {
    /// Items decoded from a body as it arrives.
    Decoding(Box<Decoder<T>>),
    /// Items that your code produces. `keep_alive`: the quiet time after which an event stream sends a comment.
    Produced { feed: Feed<T>, keep_alive: Option<Duration> },
}

/// How long an event stream stays quiet before it sends an empty comment, unless
/// [`Items::keep_alive`](super::Items::keep_alive) sets another time. It is the interval that the HTML standard suggests
/// for server-sent events. Common proxies close a connection that is idle for 60 seconds.
pub(super) const KEEP_ALIVE: Duration = Duration::from_secs(15);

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
    pub(super) fn with(inner: Inner<T>) -> Self {
        Self(crate::source::shared(inner))
    }

    /// Returns the items of `feed`.
    pub(crate) fn produced(feed: Feed<T>) -> Self {
        Self::with(Inner::Produced { feed, keep_alive: None })
    }

    /// Runs `f` on the keep-alive time of items that your code produces. `None` for a body that arrives.
    pub(super) fn keep_alive<R>(&self, f: impl FnOnce(&mut Option<Duration>) -> R) -> Option<R> {
        let mut held = self.0.lock().ok()?;
        match held.as_mut()? {
            Inner::Produced { keep_alive, .. } => Some(f(keep_alive)),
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
        self.decoder(|items| items.state.sse().map(|sse| sse.link = None));
        self
    }

    /// Sends the request again through `reconnect` when an event stream ends or breaks off.
    #[cfg(feature = "client")]
    pub(crate) fn set_reconnect(&self, reconnect: Box<dyn Reconnect>, last_event_id: Option<&str>, idempotent: bool) {
        self.decoder(|items| {
            if let Some(sse) = items.state.sse() {
                if let Some(id) = last_event_id {
                    id.clone_into(&mut sse.last_event_id);
                }
                sse.link = Some(state::Link { again: reconnect, connecting: None, failures: 0, idempotent });
            }
        });
    }

    /// Polls what the stream pulls from. `decode` decodes an arriving body. Usually no clone shares the stream. Then it
    /// is polled without the lock.
    pub(super) fn poll_with(
        &mut self,
        cx: &mut Context<'_>,
        decode: Decode<T>,
    ) -> Poll<Option<Result<T, ClientError>>> {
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
    #[doc(hidden)]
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

    /// Limits the time of each pattern match while an item decodes.
    #[doc(hidden)]
    #[must_use]
    pub fn max_pattern_time(self, limit: Option<Duration>) -> Self {
        self.decoder(|items| items.max_pattern_time = limit);
        self
    }

    /// Limits the bytes of one item, and of an answer that a reconnection reads instead of the stream.
    #[doc(hidden)]
    #[must_use]
    pub fn max_item_bytes(self, limit: usize) -> Self {
        self.decoder(|items| items.max_item_bytes = limit);
        self
    }

    /// Checks the sequence against `limits` as its items arrive.
    #[doc(hidden)]
    #[must_use]
    pub fn limited(self, limits: Limits) -> Self
    where
        T: Serialize,
    {
        let key: fn(&T) -> Option<u128> = crate::checks::unique_fingerprint::<T>;
        self.decoder(|items| {
            items.counted = Some(Box::new(Counted { limits, count: 0, seen: BTreeSet::new(), key, short: false }));
        });
        self
    }

    /// Returns the parts of a `multipart/*` body. It is a response with this status and `Content-Type`. The parts are
    /// decoded as they arrive. Without a valid boundary the only item is an error.
    #[cfg(feature = "base64")]
    #[must_use]
    #[doc(hidden)]
    pub fn multipart(status: Option<u16>, body: ByteStream, content_type: &str) -> Self {
        let (needle, body) = match crate::codec::parts::boundary_of(content_type) {
            Ok(boundary) => (format!("\r\n--{boundary}"), body),
            Err(e) => {
                let error = status.fail(DecodeError::malformed(b"", e));
                (String::new(), ByteStream::chunks(futures_util::stream::iter([Err(error)]), None))
            }
        };
        let closed = needle.is_empty();
        Self::with(Inner::Decoding(Box::new(Decoder::new(status, body, State::Multipart { needle, closed }))))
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
