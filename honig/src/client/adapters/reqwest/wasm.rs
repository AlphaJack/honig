//! reqwest from a browser. `fetch` accepts no streamed request body. So its pieces are collected first. Responses
//! stream.

use crate::{Body, ClientError};

/// Returns a client. The browser's `fetch` follows redirects itself.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::new()
}

/// Returns the whole body in one buffer.
pub(crate) async fn body(body: Body) -> Result<reqwest::Body, ClientError> {
    Ok(body.collect().await?.into())
}

/// Returns the response body a chunk at a time as `fetch` receives it. The `Response` of wasm32 has no `chunk`.
pub(crate) fn chunks(resp: reqwest::Response) -> impl futures_core::Stream<Item = Result<bytes::Bytes, ClientError>> {
    futures_util::StreamExt::map(resp.bytes_stream(), |b| b.map_err(|e| ClientError::transport(e.without_url())))
}
