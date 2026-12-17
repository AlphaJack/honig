//! reqwest from a browser. `fetch` accepts no streamed request body. So its pieces are collected first. Responses
//! stream.

use crate::{Body, ClientError};

/// Returns the whole body in one buffer.
pub(crate) async fn body(body: Body) -> Result<reqwest::Body, ClientError> {
    Ok(body.collect().await?.into())
}

/// Returns the response body a chunk at a time as `fetch` receives it. The `Response` of wasm32 has no `chunk`.
pub(crate) fn chunks(resp: reqwest::Response) -> impl futures_core::Stream<Item = Result<bytes::Bytes, ClientError>> {
    futures_util::StreamExt::map(resp.bytes_stream(), |b| b.map_err(|e| ClientError::transport(e.without_url())))
}

/// Returns the body of the answer `resp` to an HTTP/1.1 upgrade as it is: `fetch` cannot upgrade a connection, so the
/// handshake fails on the status of the answer and `frames` never go out.
#[cfg(feature = "websockets")]
pub(crate) async fn upgrade(resp: reqwest::Response, frames: Body) -> Result<Body, ClientError> {
    drop(frames);
    Ok(Body::stream(crate::ByteStream::chunks(chunks(resp), None)))
}
