//! The body of a request that a server reads, in the `http` crate's types that hyper and axum speak: for an operation
//! and for a WebSocket.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, ready};

use crate::{ClientError, Rejection, source::BodyError, source::BodySource, source::CollectFuture};
use std::fmt;

/// Returns the `Content-Length` that a request declares. It sizes the buffer of its body.
pub(crate) fn content_length(headers: &http::HeaderMap) -> Option<usize> {
    headers.get(http::header::CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
}

/// How long a body past the limit is read on and dropped before the server refuses it.
const DRAIN_TIME: std::time::Duration = std::time::Duration::from_secs(2);

/// How much of a body past the limit is read on and dropped, in limits.
const DRAIN_LIMITS: usize = 4;

/// How many bodies past the limit one server reads on at the same time. Each holds its connection and its buffers while
/// it is read on, so past this many a refused body is not read on: its connection closes after the answer.
const DRAINS: usize = 1024;

/// The bodies past the limit that one server reads on now.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drains(Arc<AtomicUsize>);

impl Drains {
    /// Returns a place to read on one more body, or `None` when [`DRAINS`] bodies are read on already.
    fn take(&self) -> Option<Place> {
        let place = Place(Arc::clone(&self.0));
        (self.0.fetch_add(1, Ordering::AcqRel) < DRAINS).then_some(place)
    }
}

/// One body read on past the limit. Dropping it frees its place.
struct Place(Arc<AtomicUsize>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What is read of a body after it went past the limit, before the refusal (RFC 9112 section 9.6). Over HTTP/1.1 a
/// server that stops reading closes the connection, and a client that still sends gets a broken pipe instead of the
/// answer. Bounded by bytes, by [`DRAIN_TIME`] and by [`DRAINS`]: a refused body is never received whole.
struct Drain {
    left: usize,
    deadline: Option<crate::transport::BoxFuture<'static, ()>>,
    drains: Option<Drains>,
    place: Option<Place>,
}

impl Drain {
    /// Reads on nothing: HTTP/2 refuses the stream and keeps the connection.
    const fn none() -> Self {
        Self { left: 0, deadline: None, drains: None, place: None }
    }

    /// Reads on up to `bytes` while one of the `drains` is free.
    const fn new(bytes: usize, drains: Drains) -> Self {
        Self { left: bytes, deadline: None, drains: Some(drains), place: None }
    }

    /// Reads and drops frames of `body` until the body ends, or the bytes or the time of the drain run out. Reads
    /// nothing when [`DRAINS`] other bodies are read on already.
    fn poll<B: http_body::Body<Data = bytes::Bytes> + Unpin>(
        &mut self,
        body: &mut B,
        cx: &mut Context<'_>,
    ) -> Poll<()> {
        if self.place.is_none() {
            self.place = self.drains.take().and_then(|drains| drains.take());
        }
        if self.place.is_none() {
            self.left = 0;
        }
        let done = self.read_on(body, cx);
        if done.is_ready() {
            self.left = 0;
            self.place = None;
        }
        done
    }

    /// Reads and drops frames of `body` until the body ends or the bytes or the time of the drain run out.
    fn read_on<B: http_body::Body<Data = bytes::Bytes> + Unpin>(
        &mut self,
        body: &mut B,
        cx: &mut Context<'_>,
    ) -> Poll<()> {
        if self.left == 0 {
            return Poll::Ready(());
        }
        let deadline = self.deadline.get_or_insert_with(|| Box::pin(crate::transport::sleep(DRAIN_TIME)));
        if deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(());
        }
        loop {
            match ready!(Pin::new(&mut *body).poll_frame(cx)) {
                None | Some(Err(_)) => return Poll::Ready(()),
                Some(Ok(frame)) => {
                    self.left = self.left.saturating_sub(frame.data_ref().map_or(0, bytes::Bytes::len));
                    if self.left == 0 {
                        return Poll::Ready(());
                    }
                }
            }
        }
    }
}

/// A request body that the adapter has not consumed. For an operation that decodes it the server buffers it whole into
/// a buffer sized from `Content-Length`. Otherwise a handler consumes it piece by piece. Either way it stops past
/// `limit`.
pub(crate) struct Unread<B> {
    body: B,
    hint: Option<usize>,
    limit: usize,
    seen: usize,
    drain: Drain,
}

/// Returns `body` left unread for [`Body::stream`](crate::Body::stream). Over HTTP/1 (`http1`) a body past `limit` is
/// read on and dropped for a while before the refusal, while one of the `drains` is free. HTTP/2 refuses the stream and
/// keeps the connection.
pub(crate) fn unread<B>(body: B, headers: &http::HeaderMap, limit: usize, drains: Option<&Drains>) -> crate::ByteStream
where
    B: http_body::Body<Data = bytes::Bytes> + Send + Unpin + 'static,
    B::Error: fmt::Display,
{
    let drain = drains.map_or(Drain::none(), |drains| Drain::new(limit.saturating_mul(DRAIN_LIMITS), drains.clone()));
    crate::ByteStream::new(Unread { body, hint: content_length(headers), limit, seen: 0, drain })
}

impl<B> BodySource for Unread<B>
where
    B: http_body::Body<Data = bytes::Bytes> + Send + Unpin + 'static,
    B::Error: fmt::Display,
{
    fn poll_piece(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<bytes::Bytes, ClientError>>> {
        let this = self.get_mut();
        if this.seen > this.limit {
            ready!(this.drain.poll(&mut this.body, cx));
            return Poll::Ready(Some(Err(ClientError::Rejected(Rejection::PayloadTooLarge(this.limit)))));
        }
        loop {
            let Some(frame) = ready!(Pin::new(&mut this.body).poll_frame(cx)) else { return Poll::Ready(None) };
            let data = match frame {
                Err(e) => return Poll::Ready(Some(Err(ClientError::Rejected(Rejection::Unreadable(e.to_string()))))),
                Ok(frame) => match frame.into_data() {
                    Ok(data) if !data.is_empty() => data,
                    Ok(_) | Err(_) => continue,
                },
            };
            this.seen += data.len();
            if this.seen > this.limit {
                ready!(this.drain.poll(&mut this.body, cx));
                return Poll::Ready(Some(Err(ClientError::Rejected(Rejection::PayloadTooLarge(this.limit)))));
            }
            return Poll::Ready(Some(Ok(data)));
        }
    }

    fn limit(self: Pin<&mut Self>, bytes: usize) {
        let this = self.get_mut();
        this.limit = bytes;
        if this.drain.left > 0 {
            this.drain.left = bytes.saturating_mul(DRAIN_LIMITS);
        }
    }

    fn collect(self: Pin<Box<Self>>, limit: usize) -> CollectFuture {
        let Self { body, hint, limit: own, drain, .. } = *Pin::into_inner(self);
        Box::pin(read_body(body, hint, limit.min(own), drain))
    }
}

/// Returns the whole body in one buffer allocated once. A body of one frame is that frame, not a copy. With its size
/// known from `Content-Length` (`hint`) or from the body, each frame is appended to a buffer of that size and then
/// dropped, so the body is in memory once. Otherwise the frames are kept and joined at the end into a buffer of their
/// total, and never grown frame by frame. Buffering stops past `limit`.
async fn read_body<B>(
    mut body: B,
    hint: Option<usize>,
    limit: usize,
    mut drain: Drain,
) -> Result<bytes::Bytes, BodyError>
where
    B: http_body::Body<Data = bytes::Bytes> + Unpin,
    B::Error: fmt::Display,
{
    let known = hint.or_else(|| http_body::Body::size_hint(&body).exact().and_then(|n| usize::try_from(n).ok()));
    let (mut frames, mut joined, mut read) = (Vec::<bytes::Bytes>::new(), None::<Vec<u8>>, 0);
    while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        let frame = frame.map_err(|e| BodyError::Unreadable(e.to_string()))?;
        let Ok(data) = frame.into_data() else { continue };
        read += data.len();
        if read > limit {
            break;
        }
        match (&mut joined, known) {
            (Some(out), _) => out.extend_from_slice(&data),
            (None, Some(size)) if !frames.is_empty() => {
                let mut out = Vec::with_capacity(size.min(limit).max(read));
                for f in std::mem::take(&mut frames) {
                    out.extend_from_slice(&f);
                }
                out.extend_from_slice(&data);
                joined = Some(out);
            }
            (None, _) => frames.push(data),
        }
    }
    if read > limit {
        std::future::poll_fn(|cx| drain.poll(&mut body, cx)).await;
        return Err(BodyError::TooLarge);
    }
    Ok(match (joined, frames.len()) {
        (Some(out), _) => out.into(),
        (None, 1) => frames.pop().unwrap_or_default(),
        (None, _) => {
            let mut out = Vec::with_capacity(read);
            for f in &frames {
                out.extend_from_slice(f);
            }
            out.into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body of one frame is that frame: buffering it copies nothing, so a large body is in memory once.
    #[test]
    fn a_body_of_one_frame_is_not_copied() {
        let frame = bytes::Bytes::from(vec![7; 1 << 10]);
        let read =
            crate::block_on(read_body(crate::Body::new(frame.clone()), Some(frame.len()), 1 << 20, Drain::none()))
                .ok()
                .unwrap_or_default();
        assert_eq!(read.as_ptr(), frame.as_ptr());
        assert!(matches!(
            crate::block_on(read_body(crate::Body::new(frame), None, 10, Drain::none())),
            Err(BodyError::TooLarge)
        ));
    }

    fn unread_of(frames: &[&'static str], limit: usize) -> Unread<crate::Body> {
        let frames: Vec<_> = frames.iter().map(|f| Ok(bytes::Bytes::from_static(f.as_bytes()))).collect();
        let body = crate::Body::from(crate::ByteStream::chunks(futures_util::stream::iter(frames), None));
        Unread { body, hint: None, limit, seen: 0, drain: Drain::none() }
    }

    fn pieces(mut unread: Unread<crate::Body>, polls: usize) -> Vec<Option<Result<bytes::Bytes, ClientError>>> {
        let mut cx = Context::from_waker(std::task::Waker::noop());
        (0..polls)
            .map(|_| match Pin::new(&mut unread).poll_piece(&mut cx) {
                Poll::Ready(piece) => piece,
                Poll::Pending => panic!("pending"),
            })
            .collect()
    }

    /// A body of exactly `limit` bytes is read whole. A body past it is too large, and stays too large. An empty
    /// frame is no piece.
    #[test]
    fn an_unread_body_stops_only_past_its_limit() {
        let read = pieces(unread_of(&["", "abcd", "e"], 5), 3);
        assert!(matches!(read.as_slice(), [Some(Ok(a)), Some(Ok(b)), None] if a == "abcd" && b == "e"), "{read:?}");
        let past = pieces(unread_of(&["abcd", "efgh"], 5), 3);
        assert!(
            matches!(
                past.as_slice(),
                [
                    Some(Ok(_)),
                    Some(Err(ClientError::Rejected(Rejection::PayloadTooLarge(5)))),
                    Some(Err(ClientError::Rejected(Rejection::PayloadTooLarge(5))))
                ]
            ),
            "{past:?}"
        );
    }

    /// A new limit moves the bytes read on past it, and only for a body that reads on at all.
    #[test]
    fn a_new_limit_moves_only_a_drain_that_reads_on() {
        let mut reads_on = unread_of(&[], 10);
        reads_on.drain = Drain::new(40, Drains::default());
        Pin::new(&mut reads_on).limit(3);
        assert_eq!(reads_on.drain.left, 3 * DRAIN_LIMITS);
        let mut refuses = unread_of(&[], 10);
        Pin::new(&mut refuses).limit(3);
        assert_eq!(refuses.drain.left, 0);
    }

    /// A body of exactly `limit` bytes is buffered.
    #[test]
    fn a_body_of_its_limit_is_buffered() {
        let read =
            crate::block_on(read_body(crate::Body::new(bytes::Bytes::from_static(b"abc")), None, 3, Drain::none()));
        assert_eq!(read.ok().as_deref(), Some(&b"abc"[..]));
    }
}
