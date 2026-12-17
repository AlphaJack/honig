//! A request body as reqwest sends it natively: streamed piece by piece.

use crate::{Body, ClientError};

/// Returns a client that follows no redirect.
///
/// # Panics
///
/// When the TLS backend cannot start, as `reqwest::Client::new` does.
#[expect(clippy::expect_used, reason = "as `reqwest::Client::new`")]
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().expect("the TLS backend starts")
}

/// Returns the body as it is: bytes in one buffer go out with their length.
#[expect(clippy::unused_async, reason = "the same signature as wasm32's, which collects the pieces first")]
pub(crate) async fn body(body: Body) -> Result<reqwest::Body, ClientError> {
    Ok(body.into())
}

/// Bytes in one buffer go out with their length. A body that streams goes out chunk by chunk.
impl From<Body> for reqwest::Body {
    fn from(body: Body) -> Self {
        if body.is_streamed() { Self::wrap(body) } else { body.into_parts().0.into() }
    }
}

/// Returns the response body a chunk at a time as it arrives.
pub(crate) fn chunks(resp: reqwest::Response) -> impl futures_core::Stream<Item = Result<bytes::Bytes, ClientError>> {
    futures_util::stream::unfold(resp, |mut resp| async move {
        let chunk = resp.chunk().await.map_err(|e| ClientError::transport(e.without_url())).transpose()?;
        Some((chunk, resp))
    })
}

/// How many bytes one read from an upgraded connection takes at most.
#[cfg(feature = "websockets")]
const READ: usize = 16 * 1024;

/// Returns the body of the answer `resp` to an HTTP/1.1 upgrade. After `101` it brings the bytes of the upgraded
/// connection, and a task on the current tokio runtime writes `frames`, the request body, to it.
#[cfg(feature = "websockets")]
pub(crate) async fn upgrade(resp: reqwest::Response, frames: Body) -> Result<Body, ClientError> {
    use futures_util::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if resp.status() != http::StatusCode::SWITCHING_PROTOCOLS {
        return Ok(Body::stream(crate::ByteStream::chunks(chunks(resp), None)));
    }
    let (read, mut write) =
        tokio::io::split(resp.upgrade().await.map_err(|e| ClientError::transport(e.without_url()))?);
    tokio::spawn(async move {
        let mut frames = frames.into_stream();
        while let Some(Ok(frame)) = frames.next().await {
            if write.write_all(&frame).await.is_err() {
                return;
            }
        }
        let _ignored = write.shutdown().await;
    });
    let inbound = futures_util::stream::unfold((read, bytes::BytesMut::new()), |(mut read, mut buf)| async move {
        buf.reserve(READ);
        match read.read_buf(&mut buf).await {
            Ok(0) => None,
            Ok(_) => Some((Ok(buf.split().freeze()), (read, buf))),
            Err(e) => Some((Err(ClientError::transport(e)), (read, buf))),
        }
    });
    Ok(Body::stream(crate::ByteStream::chunks(inbound, None)))
}
