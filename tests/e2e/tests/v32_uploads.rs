//! Hand-written checks for the `uploads` fixture: a binary request body reaches the handler as it arrives.

use e2e::v32_uploads::api::Problem;
use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};

use e2e::v32_uploads::api::{self, operations as ops, types};
use futures_util::StreamExt;
use honig::http::StatusCode;

/// Counts what arrives; refuses a body that was buffered whole before the handler ran.
struct Server;

impl api::Api for Server {
    async fn put_file(&self, req: ops::put_file::HandlerRequest) -> Result<ops::put_file::Response, api::ApiError> {
        let mut body = req.params.body;
        if !body.is_streamed() {
            let problem = Problem::new(StatusCode::INTERNAL_SERVER_ERROR, "the body was buffered before the handler");
            return Err(problem.into());
        }
        let (mut bytes, mut chunks) = (0, 0);
        while let Some(chunk) = body.next().await {
            bytes += chunk?.len();
            chunks += 1;
        }
        Ok(ops::put_file::Response::Ok(
            types::PutFileOk::builder().bytes(i64::try_from(bytes).unwrap()).chunks(chunks).build(),
        ))
    }
}

/// A request body sent in these frames.
struct Frames(VecDeque<bytes::Bytes>);

impl http_body::Body for Frames {
    type Data = bytes::Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<bytes::Bytes>, Self::Error>>> {
        Poll::Ready(self.get_mut().0.pop_front().map(|b| Ok(http_body::Frame::data(b))))
    }
}

#[cfg(feature = "axum")]
async fn put(limit: usize, frames: &[&'static [u8]]) -> (u16, String) {
    use tower::ServiceExt;
    let body = axum::body::Body::new(Frames(frames.iter().map(|f| bytes::Bytes::from_static(f)).collect()));
    let req = http::Request::put("/files/a.bin")
        .header("host", "localhost")
        .header("content-type", "application/octet-stream")
        .body(body);
    let service = api::Server::new(Server).max_body_bytes(limit).into_service();
    let router = axum::Router::new().fallback_service(service);
    let resp = router.oneshot(req.unwrap()).await.unwrap();
    let status = resp.status().as_u16();
    let bytes = http_body_util::BodyExt::collect(resp.into_body()).await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(feature = "axum")]
#[tokio::test]
async fn an_axum_upload_reaches_the_handler_frame_by_frame() {
    assert_eq!(put(1 << 20, &[b"abc", b"de", b"f"]).await, (200, r#"{"bytes":6,"chunks":3}"#.to_owned()));
}

#[cfg(feature = "axum")]
#[tokio::test]
async fn an_upload_past_the_limit_fails_where_it_crosses_it() {
    let (status, _) = put(4, &[b"abc", b"de"]).await;
    assert_eq!(status, 413);
}

#[tokio::test]
async fn a_streamed_client_upload_reaches_the_handler_streamed() {
    let service = api::Server::new(Server).into_service();
    let client = api::Client::new("", service).unwrap();
    let pieces = futures_util::stream::iter(vec![b"ab".to_vec(), b"cd".to_vec()]);
    let params = ops::put_file::Params::new("a.bin", api::Blob::stream(pieces));
    let resp = client.put_file(params).await.unwrap();
    assert_eq!(resp, ops::put_file::Response::Ok(types::PutFileOk::builder().bytes(4).chunks(2).build()));
}
