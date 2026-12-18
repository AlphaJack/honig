//! `reqwest-middleware` stacks as a [`ReqwestTransport`] client.

use std::future::Future;

use crate::{
    ClientError, Execute, ReqwestTransport,
    transport::{BoxFuture, MaybeSend},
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
        mut extensions: http::Extensions,
    ) -> impl Future<Output = Result<reqwest::Response, ClientError>> + MaybeSend {
        let client = self.clone();
        async move {
            client.execute_with_extensions(req, &mut extensions).await.map_err(|e| match e {
                reqwest_middleware::Error::Reqwest(e) => super::reqwest::transport(e),
                other @ reqwest_middleware::Error::Middleware(_) => ClientError::transport(other),
            })
        }
    }
}

/// A middleware that only requests safe to send again pass through. The others skip it.
///
/// Those are the idempotent methods `GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS` and `TRACE` (RFC 9110 section 9.2.2), and
/// a request of an operation whose description declares the `Idempotency-Key` header: the server runs it once per key
/// (draft-ietf-httpapi-idempotency-key-header). The header alone does not count: a server that does not know it sends a
/// second order.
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
    ) -> BoxFuture<'d, reqwest_middleware::Result<reqwest::Response>>
    where
        'a: 'd,
        'b: 'd,
        'c: 'd,
        Self: 'd,
    {
        if req.method().is_idempotent()
            || extensions.get::<crate::client::transport::DeclaresIdempotencyKey>().is_some()
        {
            self.0.handle(req, extensions, next)
        } else {
            Box::pin(next.run(req, extensions))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::transport::DeclaresIdempotencyKey;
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
        ) -> BoxFuture<'d, reqwest_middleware::Result<reqwest::Response>>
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
        ) -> BoxFuture<'d, reqwest_middleware::Result<reqwest::Response>>
        where
            'a: 'd,
            'b: 'd,
            'c: 'd,
            Self: 'd,
        {
            Box::pin(async { Ok(reqwest::Response::from(http::Response::new(""))) })
        }
    }

    /// A `GET` reaches the wrapped middleware. A `POST` or a `PATCH` reaches it only when its operation declares the
    /// `Idempotency-Key` header: the header alone does not count.
    #[test]
    fn a_post_of_an_operation_that_declares_an_idempotency_key_passes() {
        let reached = Arc::new(AtomicU32::new(0));
        let stack = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
            .with(IdempotentOnly(Counted(Arc::clone(&reached))))
            .with(Answered)
            .build();
        let url = "http://shop.test/orders";
        let keyed = |req: reqwest_middleware::RequestBuilder| req.header("idempotency-key", "9b1f6c2e");
        let declared = |req: reqwest_middleware::RequestBuilder| keyed(req).with_extension(DeclaresIdempotencyKey);
        let mut sent = vec![];
        for req in [
            stack.get(url),
            keyed(stack.post(url)),
            keyed(stack.patch(url)),
            declared(stack.post(url)),
            declared(stack.patch(url)),
        ] {
            crate::block_on(req.send()).unwrap();
            sent.push(reached.swap(0, Ordering::Relaxed));
        }
        assert_eq!(sent, [1, 0, 0, 1, 1]);
    }

    /// The transport hands the extensions of a generated request to the stack: the mark reaches `IdempotentOnly`.
    #[test]
    fn the_transport_hands_the_mark_to_the_stack() {
        let reached = Arc::new(AtomicU32::new(0));
        let stack = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
            .with(IdempotentOnly(Counted(Arc::clone(&reached))))
            .with(Answered)
            .build();
        let mut transport = ReqwestMiddlewareTransport::with_client(stack);
        let mut sent = vec![];
        for marked in [false, true] {
            let mut req = http::Request::post("http://shop.test/orders").body(crate::Body::default()).unwrap();
            if marked {
                req.extensions_mut().insert(DeclaresIdempotencyKey);
            }
            crate::block_on(tower_service::Service::call(&mut transport, req)).unwrap();
            sent.push(reached.swap(0, Ordering::Relaxed));
        }
        assert_eq!(sent, [0, 1]);
    }
}
