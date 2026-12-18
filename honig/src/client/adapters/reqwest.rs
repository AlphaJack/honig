//! `reqwest` transport. It is included when the crate depends on `reqwest`. With `reqwest-middleware` the same
//! transport sends through a middleware stack. Retries, tracing and caching come from the stack that you build.

use std::future::Future;

use crate::transport::BoxFuture;
use crate::{Body, ByteStream, ClientError, Request, Response, transport::MaybeSend, transport::MaybeSync};

/// A client that sends a built `reqwest` request: `reqwest::Client` or a `reqwest-middleware` stack.
pub trait Execute: crate::sealed::Sealed + Clone + MaybeSend + MaybeSync + 'static {
    /// Sends `req` and returns once the response headers are in. `extensions` are those of the request before it became a
    /// `reqwest::Request`, which keeps its own out of reach.
    fn execute(
        &self,
        req: reqwest::Request,
        extensions: http::Extensions,
    ) -> impl Future<Output = Result<reqwest::Response, ClientError>> + MaybeSend;
}

impl crate::sealed::Sealed for reqwest::Client {}

impl Execute for reqwest::Client {
    fn execute(
        &self,
        req: reqwest::Request,
        _: http::Extensions,
    ) -> impl Future<Output = Result<reqwest::Response, ClientError>> + MaybeSend {
        let sent = Self::execute(self, req);
        async move { sent.await.map_err(transport) }
    }
}

/// `reqwest` transport: `api::Client::new("https://api.example.com", api::ReqwestTransport::new())?`.
///
/// TLS comes from your own `reqwest` dependency: honig turns off its default features, so cargo adds the ones that
/// your crate turns on. With none of `rustls` or `native-tls` every `https` request fails.
#[derive(Debug, Clone)]
pub struct ReqwestTransport<C = reqwest::Client> {
    /// The underlying client. Configure timeouts, proxies, TLS or the middleware stack on it.
    client: C,
}

impl ReqwestTransport {
    /// Creates a transport with a default client that follows no redirect: a `3xx` is the answer, as the description
    /// declares it, and a request never reaches an address that its caller did not name. To follow redirects, pass a
    /// client that does to [`with_client`](Self::with_client).
    ///
    /// # Panics
    ///
    /// When the TLS backend cannot start, as `reqwest::Client::new` does.
    #[must_use]
    pub fn new() -> Self {
        Self::with_client(imp::client())
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> ReqwestTransport<C> {
    /// Creates a transport over `client`.
    #[must_use]
    pub const fn with_client(client: C) -> Self {
        Self { client }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod wasm;

#[cfg(not(target_arch = "wasm32"))]
use native as imp;
#[cfg(target_arch = "wasm32")]
use wasm as imp;

impl<C: Execute> ReqwestTransport<C> {
    /// Sends `req` and returns the response once its head is in.
    fn start(&self, req: Request) -> impl Future<Output = Result<reqwest::Response, ClientError>> + MaybeSend + use<C> {
        let client = self.client.clone();
        async move {
            let (mut head, body) = req.into_parts();
            let extensions = std::mem::take(&mut head.extensions);
            let req = http::Request::from_parts(head, imp::body(body).await?);
            client.execute(reqwest::Request::try_from(req).map_err(transport)?, extensions).await
        }
    }
}

/// Returns the failure of reqwest without its URL, whose query may contain an API key.
pub(crate) fn transport(e: reqwest::Error) -> ClientError {
    ClientError::transport(e.without_url())
}

/// Returns the status and headers of `resp` around `body`.
fn response(resp: &reqwest::Response, body: Body) -> Response {
    let mut out = Response::new(body);
    *out.status_mut() = resp.status();
    out.headers_mut().clone_from(resp.headers());
    out
}

impl<C: Execute> tower_service::Service<Request> for ReqwestTransport<C> {
    type Response = Response;
    type Error = ClientError;
    type Future = BoxFuture<'static, Result<Response, ClientError>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), ClientError>> {
        std::task::Poll::Ready(Ok(()))
    }

    /// Returns once the head has arrived. The body arrives a chunk at a time.
    fn call(&mut self, req: Request) -> Self::Future {
        #[cfg(feature = "websocket")]
        if req.headers().contains_key(http::header::UPGRADE) && req.version() == http::Version::HTTP_11 {
            let (head, frames) = req.into_parts();
            let started = self.start(Request::from_parts(head, Body::default()));
            return Box::pin(async move {
                let resp = started.await?;
                let head = response(&resp, Body::default());
                let body = imp::upgrade(resp, frames).await?;
                Ok(head.map(|_| body))
            });
        }
        let started = self.start(req);
        Box::pin(async move {
            let resp = started.await?;
            let head = response(&resp, Body::default());
            // The stated length lets `collect` reserve the body once. reqwest gives none while it decompresses.
            let len = resp.content_length();
            Ok(head.map(|_| Body::stream(ByteStream::chunks(imp::chunks(resp), len))))
        })
    }
}
