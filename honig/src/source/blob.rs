//! Binary bodies: every byte in memory, or bytes that arrive or leave a chunk at a time, whole or by range.

use std::borrow::Cow;
use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use futures_core::Stream;

use super::{Body, BodySource, ByteStream, Feed};
use crate::ClientError;

/// A binary body: every byte in memory or a body that arrives or leaves a chunk at a time.
///
/// A large download or upload streams. Clients receive responses as `Bytes`. `<op>_stream` yields chunks as they
/// arrive. Server handlers receive binary request bodies as `Stream`: an upload is never buffered whole. A `Blob` is a
/// `Stream` of its chunks.
///
/// It may carry its media type, as a browser `Blob` does. A body that the description declares as a range
/// (`image/*`, `*/*`) goes out with it. A client and a server fill it from the `Content-Type` of such a body.
#[derive(Debug, Clone)]
pub struct Blob {
    body: BlobBody,
    media_type: Option<Cow<'static, str>>,
}

/// The bytes of a [`Blob`].
#[derive(Debug, Clone)]
enum BlobBody {
    /// Every byte in memory. Clones share the buffer. So the same `Params` given to a client again copies nothing.
    Bytes(bytes::Bytes),
    /// Chunks still to come: a request body the server has not consumed or chunks that your code produces.
    Stream(ByteStream),
}

impl Blob {
    /// Returns a body of the chunks that `chunks` produces while it is sent.
    pub fn stream<S, B>(chunks: S) -> Self
    where
        S: Stream<Item = B> + Send + 'static,
        B: Into<bytes::Bytes>,
    {
        Self::of(BlobBody::Stream(ByteStream::chunks(futures_util::StreamExt::map(chunks, |b| Ok(b.into())), None)))
    }

    /// Returns a body of the chunks that `chunks` produces while it is sent, any of which can fail.
    ///
    /// An error ends the body as failed: the response breaks off instead of finishing, so the receiver gets an error
    /// and never takes a short body for a whole one.
    pub fn try_stream<S, B, E>(chunks: S) -> Self
    where
        S: Stream<Item = Result<B, E>> + Send + 'static,
        B: Into<bytes::Bytes>,
        E: fmt::Display,
    {
        let chunks = futures_util::StreamExt::map(chunks, |chunk| {
            chunk.map(Into::into).map_err(|e| ClientError::Encode(e.to_string()))
        });
        Self::of(BlobBody::Stream(ByteStream::chunks(chunks, None)))
    }

    /// Returns a body of chunks that add up to `len` bytes. It goes out with `Content-Length` and not chunked, so a
    /// server that accepts no chunked body accepts it. Chunks that add up to another length fail the request.
    pub fn sized<S, B>(len: u64, chunks: S) -> Self
    where
        S: Stream<Item = B> + Send + 'static,
        B: Into<bytes::Bytes>,
    {
        Self::of(BlobBody::Stream(ByteStream::chunks(
            futures_util::StreamExt::map(chunks, |b| Ok(b.into())),
            Some(len),
        )))
    }

    /// Returns a body of `len` bytes that can start anywhere in it, such as a file. `open(first, last)` gives the
    /// chunks of bytes `first` to `last`, both included. The server calls it once, when it sends the body: for the
    /// whole body or for the one range that a `Range` request asks for. A download that broke off then resumes and a
    /// player seeks without the bytes before them being loaded. Chunks that add up to another length fail the response.
    pub fn ranged<F, S, B>(len: u64, open: F) -> Self
    where
        F: FnOnce(u64, u64) -> S + Send + 'static,
        S: Stream<Item = B> + Send + 'static,
        B: Into<bytes::Bytes>,
    {
        let open: Open =
            Box::new(move |first, last| Box::pin(futures_util::StreamExt::map(open(first, last), |b| Ok(b.into()))));
        Self::of(BlobBody::Stream(ByteStream::new(Ranged { len, first: 0, left: len, open: Some(open), chunks: None })))
    }

    const fn of(body: BlobBody) -> Self {
        Self { body, media_type: None }
    }

    /// Returns the same body with its media type, such as `image/png`. It goes out as the `Content-Type` of a body that
    /// the description declares as a range it fits (`image/*`). A type outside that range goes out as
    /// `application/octet-stream`. A client gets the type back with [`Blob::media_type`].
    #[must_use]
    pub fn with_media_type(mut self, media_type: impl Into<Cow<'static, str>>) -> Self {
        self.media_type = Some(media_type.into());
        self
    }

    /// Returns the media type: the one given with [`Blob::with_media_type`] or the `Content-Type` it was received with.
    pub fn media_type(&self) -> Option<&str> {
        self.media_type.as_deref()
    }

    /// Returns the same body with the media type of a `Content-Type` that was received. An empty one gives none.
    #[must_use]
    #[doc(hidden)]
    pub fn with_content_type(self, content_type: &str) -> Self {
        let media_type = content_type.trim();
        if media_type.is_empty() { self } else { self.with_media_type(media_type.to_owned()) }
    }

    /// Returns whether chunks are still to come. A request body that the server has not consumed has them.
    pub const fn is_streamed(&self) -> bool {
        matches!(self.body, BlobBody::Stream(_))
    }

    /// Returns the bytes if they are in memory.
    pub fn into_bytes(self) -> Option<Vec<u8>> {
        match self.body {
            BlobBody::Bytes(b) => Some(Vec::from(b)),
            BlobBody::Stream(_) => None,
        }
    }

    /// Returns every byte in one buffer.
    ///
    /// # Errors
    /// As [`ByteStream::collect`].
    pub async fn collect(self) -> Result<Vec<u8>, ClientError> {
        match self.body {
            BlobBody::Bytes(b) => Ok(Vec::from(b)),
            BlobBody::Stream(s) => s.collect().await,
        }
    }

    /// Returns the same body with every byte in memory, and its media type: an upload stored as it came.
    ///
    /// # Errors
    /// As [`ByteStream::collect`].
    pub async fn buffered(self) -> Result<Self, ClientError> {
        let body = match self.body {
            BlobBody::Bytes(b) => BlobBody::Bytes(b),
            BlobBody::Stream(s) => BlobBody::Bytes(s.collect_bytes(usize::MAX).await?),
        };
        Ok(Self { body, media_type: self.media_type })
    }

    /// Returns the body as a request or a response carries it: bytes or chunks still to come. Shared bytes are not
    /// copied.
    pub fn into_body(self) -> Body {
        match self.body {
            BlobBody::Bytes(b) => Body::new(b),
            BlobBody::Stream(stream) => Body::stream(stream),
        }
    }

    /// Returns a binary response body as the client received it: still arriving when `stream` has its source, else
    /// `bytes`.
    #[doc(hidden)]
    pub fn from_response(bytes: bytes::Bytes, stream: ByteStream) -> Self {
        if !stream.is_present() {
            return Self::of(BlobBody::Bytes(bytes));
        }
        if bytes.is_empty() {
            return Self::of(BlobBody::Stream(stream));
        }
        // Bytes that arrived with the head come first.
        let size = stream.size().map(|s| s + bytes.len() as u64);
        let first = futures_util::stream::once(std::future::ready(Ok(bytes)));
        Self::of(BlobBody::Stream(ByteStream::chunks(futures_util::StreamExt::chain(first, stream), size)))
    }

    /// Returns a binary request body as the server received it: arriving when the adapter left it unread in `stream`,
    /// else `body`.
    #[doc(hidden)]
    pub fn from_request(body: bytes::Bytes, stream: &ByteStream) -> Self {
        match stream.take_source() {
            Some(source) => Self::of(BlobBody::Stream(ByteStream::pinned(source))),
            None => Self::of(BlobBody::Bytes(body)),
        }
    }
}

/// The bytes at once or each chunk as it comes. Nothing follows an error.
impl Stream for Blob {
    type Item = Result<bytes::Bytes, ClientError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.get_mut().body {
            BlobBody::Bytes(b) => Poll::Ready((!b.is_empty()).then(|| Ok(std::mem::take(b)))),
            BlobBody::Stream(s) => Pin::new(s).poll_next(cx),
        }
    }
}

impl Default for Blob {
    fn default() -> Self {
        Self::of(BlobBody::Bytes(bytes::Bytes::new()))
    }
}

impl From<Vec<u8>> for Blob {
    fn from(v: Vec<u8>) -> Self {
        Self::of(BlobBody::Bytes(v.into()))
    }
}

impl From<bytes::Bytes> for Blob {
    fn from(b: bytes::Bytes) -> Self {
        Self::of(BlobBody::Bytes(b))
    }
}

impl PartialEq for Blob {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.body, &other.body) {
            (BlobBody::Bytes(a), BlobBody::Bytes(b)) => a == b,
            (BlobBody::Stream(a), BlobBody::Stream(b)) => a == b,
            (BlobBody::Bytes(_) | BlobBody::Stream(_), _) => false,
        };
        same && self.media_type == other.media_type
    }
}

impl Eq for Blob {}

/// Counts `chunk` against the `left` bytes of a body of a known length. Chunks past the length, or an end before it,
/// are an error: the receiver must never take a short or a long body for a whole one.
pub(super) fn counted(
    left: &mut u64,
    chunk: Option<Result<bytes::Bytes, ClientError>>,
) -> Option<Result<bytes::Bytes, ClientError>> {
    match chunk {
        Some(Ok(bytes)) => match left.checked_sub(bytes.len() as u64) {
            Some(rest) => {
                *left = rest;
                Some(Ok(bytes))
            }
            None => Some(Err(ClientError::Encode("the chunks are longer than the length of the body".to_owned()))),
        },
        None if *left > 0 => {
            let short = std::mem::take(left);
            Some(Err(ClientError::Encode(format!("the chunks end {short} bytes short of the length of the body"))))
        }
        other => other,
    }
}

/// What [`Blob::ranged`] calls with the first and the last byte to send.
type Open = Box<dyn FnOnce(u64, u64) -> Feed<Result<bytes::Bytes, ClientError>> + Send>;

/// A body that is opened at the bytes it sends. See [`Blob::ranged`].
struct Ranged {
    /// The length of the whole body.
    len: u64,
    first: u64,
    /// The bytes still to come.
    left: u64,
    /// Until the first piece.
    open: Option<Open>,
    chunks: Option<Feed<Result<bytes::Bytes, ClientError>>>,
}

impl BodySource for Ranged {
    fn poll_piece(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<bytes::Bytes, ClientError>>> {
        let this = self.get_mut();
        if let Some(open) = this.open.take()
            && this.left > 0
        {
            this.chunks = Some(open(this.first, this.first + this.left - 1));
        }
        let Some(chunks) = this.chunks.as_mut() else { return Poll::Ready(None) };
        let chunk = ready!(chunks.as_mut().poll_next(cx));
        Poll::Ready(counted(&mut this.left, chunk))
    }

    fn size(&self) -> Option<u64> {
        Some(self.left)
    }

    fn seekable(&self) -> Option<u64> {
        self.open.is_some().then_some(self.len)
    }

    fn cut(self: Pin<&mut Self>, first: u64, last: u64) {
        let this = self.get_mut();
        if this.open.is_some() && first <= last && last < this.len {
            (this.first, this.left) = (first, last - first + 1);
        }
    }
}
