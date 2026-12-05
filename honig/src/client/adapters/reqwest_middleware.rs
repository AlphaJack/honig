//! `reqwest-middleware` stacks as a [`ReqwestTransport`] client.

use std::future::Future;

use crate::{
    ClientError, Execute, ReqwestTransport,
    transport::{MaybeSend, Pending},
};

/// `reqwest-middleware` transport:
/// `api::Client::new("https://api.example.com", api::ReqwestMiddlewareTransport::with_client(stack))?`.
///
/// It has no `new` of its own: a second `new` on `ReqwestTransport` would make `ReqwestTransport::new()` ambiguous.
pub type ReqwestMiddlewareTransport = ReqwestTransport<reqwest_middleware::ClientWithMiddleware>;

impl crate::sealed::Sealed for reqwest_middleware::ClientWithMiddleware {}

impl Execute for reqwest_middleware::ClientWithMiddleware {
    fn execute(
        &self,
        req: reqwest::Request,
    ) -> impl Future<Output = Result<reqwest::Response, ClientError>> + MaybeSend {
        let client = self.clone();
        async move { Self::execute(&client, req).await.map_err(ClientError::transport) }
    }
}

/// A middleware that only requests of an idempotent method pass through: `GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS`
/// and `TRACE` (RFC 9110 section 9.2.2). The others skip it.
///
/// A middleware that retries sends a failed `POST` again, which may create twice. Wrapped in `IdempotentOnly` it
/// retries only what is safe to send again: `.with(IdempotentOnly(retry))`.
#[derive(Debug, Clone)]
pub struct IdempotentOnly<M>(pub M);

impl<M: reqwest_middleware::Middleware> reqwest_middleware::Middleware for IdempotentOnly<M> {
    fn handle<'a, 'b, 'c, 'd>(
        &'a self,
        req: reqwest::Request,
        extensions: &'b mut http::Extensions,
        next: reqwest_middleware::Next<'c>,
    ) -> Pending<'d, reqwest_middleware::Result<reqwest::Response>>
    where
        'a: 'd,
        'b: 'd,
        'c: 'd,
        Self: 'd,
    {
        if req.method().is_idempotent() {
            self.0.handle(req, extensions, next)
        } else {
            Box::pin(next.run(req, extensions))
        }
    }
}
