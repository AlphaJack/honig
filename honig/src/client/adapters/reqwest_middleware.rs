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

/// A middleware that only requests safe to send again pass through. The others skip it.
///
/// Those are the idempotent methods `GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS` and `TRACE` (RFC 9110 section 9.2.2), and
/// a request with an `Idempotency-Key` header, which the server runs once per key
/// (draft-ietf-httpapi-idempotency-key-header).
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
        if req.method().is_idempotent() || req.headers().contains_key("idempotency-key") {
            self.0.handle(req, extensions, next)
        } else {
            Box::pin(next.run(req, extensions))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Counts the requests that reach it and passes them on.
    struct Counted(Arc<AtomicU32>);

    impl reqwest_middleware::Middleware for Counted {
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
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(next.run(req, extensions))
        }
    }

    /// Answers without sending the request.
    struct Answered;

    impl reqwest_middleware::Middleware for Answered {
        fn handle<'a, 'b, 'c, 'd>(
            &'a self,
            _: reqwest::Request,
            _: &'b mut http::Extensions,
            _: reqwest_middleware::Next<'c>,
        ) -> Pending<'d, reqwest_middleware::Result<reqwest::Response>>
        where
            'a: 'd,
            'b: 'd,
            'c: 'd,
            Self: 'd,
        {
            Box::pin(async { Ok(reqwest::Response::from(http::Response::new(""))) })
        }
    }

    /// A `GET` and a `POST` with an `Idempotency-Key` reach the wrapped middleware, a `POST` without one skips it.
    #[test]
    fn a_post_with_an_idempotency_key_passes() {
        let reached = Arc::new(AtomicU32::new(0));
        let stack = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
            .with(IdempotentOnly(Counted(Arc::clone(&reached))))
            .with(Answered)
            .build();
        let url = "http://shop.test/orders";
        let mut sent = vec![];
        for req in [stack.get(url), stack.post(url).header("idempotency-key", "order-7"), stack.post(url)] {
            crate::block_on(req.send()).unwrap();
            sent.push(reached.swap(0, Ordering::Relaxed));
        }
        assert_eq!(sent, [1, 1, 0]);
    }
}
