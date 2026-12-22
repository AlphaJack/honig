//! The client's side of a transport.

use std::borrow::Cow;
use std::future::Future;

use tower_service::Service;

use crate::transport::{BoxFuture, MaybeSend, MaybeSync};
use crate::{Body, ClientError, Request, Response};

/// Marks a request that `IdempotentOnly` lets a retry send again for its declared `Idempotency-Key`.
#[derive(Clone, Copy, Debug)]
pub struct DeclaresIdempotencyKey;

/// The error of a tower service.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// What a generated client sends through: any tower `Service` of `http` requests.
///
/// It is a bound, not a trait to implement. Write a `Service`, or use `tower::service_fn`, a server's
/// `into_service()` or an adapter such as `ReqwestTransport`.
///
/// The response body may stream. A client collects it whole when the operation does not stream. The service is cloned
/// for each request as tower's `oneshot` does. It is `Send` natively but not on `wasm32`.
///
/// `ReqwestTransport` and `UreqTransport` share two rules:
///
/// - TLS comes from your own `reqwest` or `ureq` dependency: Honig turns off its default features, so cargo adds the
///   ones that your crate turns on. With none of `rustls` or `native-tls` every `https` request fails.
/// - Their `new` follows no redirect: a `3xx` is the answer, as the description declares it, and a request never
///   reaches an address that its caller did not give.
pub trait Transport:
    Service<Request, Response = Response, Error: Into<BoxError>, Future: MaybeSend>
    + Clone
    + MaybeSend
    + MaybeSync
    + 'static
{
}

impl<S> Transport for S where
    S: Service<Request, Response = Response, Error: Into<BoxError>, Future: MaybeSend>
        + Clone
        + MaybeSend
        + MaybeSync
        + 'static
{
}

/// A transport of any type. A generated client stores one, so the type of the client does not name its transport.
///
/// Clones share the transport. Each request clones it as [`send`] does, then sends through one boxed future.
#[derive(Clone)]
pub struct BoxTransport(std::sync::Arc<dyn Erased>);

impl BoxTransport {
    /// Returns `transport` behind a box.
    pub fn new(transport: impl Transport) -> Self {
        Self(std::sync::Arc::new(transport))
    }
}

impl std::fmt::Debug for BoxTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BoxTransport<{}>", self.0.name())
    }
}

/// A [`Transport`] without its type.
trait Erased: MaybeSend + MaybeSync {
    /// Sends `req` through a clone of the transport.
    fn call(&self, req: Request) -> BoxFuture<'static, Result<Response, BoxError>>;

    /// Returns the name of the type of the transport.
    fn name(&self) -> &'static str;
}

impl<T: Transport> Erased for T {
    fn call(&self, req: Request) -> BoxFuture<'static, Result<Response, BoxError>> {
        let mut service = self.clone();
        Box::pin(async move {
            std::future::poll_fn(|cx| service.poll_ready(cx)).await.map_err(Into::into)?;
            Service::call(&mut service, req).await.map_err(Into::into)
        })
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<T>()
    }
}

impl Service<Request> for BoxTransport {
    type Response = Response;
    type Error = BoxError;
    type Future = BoxFuture<'static, Result<Response, BoxError>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), BoxError>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request) -> Self::Future {
        self.0.call(req)
    }
}

/// Returns the failure of a service as the client reports it.
pub(crate) fn failed(e: impl Into<BoxError>) -> ClientError {
    let other: Box<dyn std::error::Error> = match e.into().downcast::<ClientError>() {
        Ok(e) => return *e,
        Err(e) => e,
    };
    ClientError::transport(other)
}

/// Sends `req` through a clone of `transport` and returns once the head of the response is in. Its body may still be
/// to come.
///
/// A request without `Host` gets the host and port of its target (RFC 9110 section 7.2), or `localhost` when the target
/// has none, as for a service in the same process.
pub fn send_streaming<T: Transport>(
    transport: &T,
    mut req: Request,
) -> impl Future<Output = Result<Response, ClientError>> + MaybeSend + use<T> {
    if !req.headers().contains_key(http::header::HOST) {
        let host = match req.uri().authority() {
            Some(authority) => match authority.port() {
                Some(port) => http::HeaderValue::try_from(format!("{}:{port}", authority.host())),
                None => http::HeaderValue::from_str(authority.host()),
            },
            None => Ok(http::HeaderValue::from_static("localhost")),
        };
        // A host of the `http` crate's `Uri` is always a valid header value.
        if let Ok(host) = host {
            req.headers_mut().insert(http::header::HOST, host);
        }
    }
    let mut service = transport.clone();
    async move {
        std::future::poll_fn(|cx| service.poll_ready(cx)).await.map_err(failed)?;
        service.call(req).await.map_err(failed)
    }
}

/// Sends `req` through a clone of `transport` and collects the response body whole, up to `limit` bytes.
///
/// # Errors
/// [`ClientError::TooLarge`] for a response body longer than `limit` bytes.
#[doc(hidden)]
pub fn send<T: Transport>(
    transport: &T,
    req: Request,
    limit: usize,
) -> impl Future<Output = Result<Response, ClientError>> + MaybeSend + use<T> {
    let sent = send_streaming(transport, req);
    async move {
        let (head, body) = sent.await?.into_parts();
        let body = Body::new(body.collect_within(limit).await?);
        Ok(Response::from_parts(head, body))
    }
}

/// The parameters of a generated client method, owned or borrowed.
///
/// `client.op(params)` moves them. `client.op(&params)` lends them. A borrowed body that the client only borrows (JSON,
/// XML, a form or multipart) is encoded from the reference. A body that it sends as it is (bytes, text or a stream) is
/// cloned as the caller would have done.
pub trait IntoArg<'a, T: Clone> {
    /// Returns the parameters as given.
    fn into_arg(self) -> Cow<'a, T>;
}

impl<'a, T: Clone> IntoArg<'a, T> for T {
    fn into_arg(self) -> Cow<'a, T> {
        Cow::Owned(self)
    }
}

impl<'a, T: Clone> IntoArg<'a, T> for &'a T {
    fn into_arg(self) -> Cow<'a, T> {
        Cow::Borrowed(self)
    }
}

/// `IntoArg<Params>` of a builder of `Params` that cannot fail: a client call accepts it without `build`. The builder is
/// `builders::Params`, given as each type parameter with the type that it converts into, or `optional::Params`.
#[doc(hidden)]
#[macro_export]
macro_rules! built_arg {
    ($($param:ident: $value:ty),*) => {
        impl<'a, $($param: Into<$value>),*> $crate::__private::IntoArg<'a, Params> for builders::Params<$($param),*> {
            fn into_arg(self) -> ::std::borrow::Cow<'a, Params> {
                ::std::borrow::Cow::Owned(self.build())
            }
        }
    };
    ($optional:ty) => {
        impl<'a> $crate::__private::IntoArg<'a, Params> for $optional {
            fn into_arg(self) -> ::std::borrow::Cow<'a, Params> {
                ::std::borrow::Cow::Owned(self.build())
            }
        }
    };
}

/// `IntoArg<Params>` of the one value that `Params::new` takes, and of each type that converts into it after `;`: a
/// client call accepts the value itself.
#[doc(hidden)]
#[macro_export]
macro_rules! value_arg {
    ($value:ty; $($converts:ty),*) => {
        impl<'a> $crate::__private::IntoArg<'a, Params> for $value {
            fn into_arg(self) -> ::std::borrow::Cow<'a, Params> {
                ::std::borrow::Cow::Owned(Params::new(self))
            }
        }
        $(impl<'a> $crate::__private::IntoArg<'a, Params> for $converts {
            fn into_arg(self) -> ::std::borrow::Cow<'a, Params> {
                ::std::borrow::Cow::Owned(Params::new(self.into()))
            }
        })*
    };
}

#[cfg(test)]
mod tests {
    use crate::{Body, Request};

    /// Returns the `Host` that a request to `target` carries when the transport gets it.
    fn host_sent(target: &str, preset: Option<&'static str>) -> Option<String> {
        let transport = tower::service_fn(|req: Request| {
            let host = req.headers().get(http::header::HOST).map(|v| v.to_str().unwrap().to_owned());
            let resp = crate::message::body_response(http::StatusCode::OK, "text/plain", host.unwrap_or_default());
            std::future::ready(Ok::<_, std::convert::Infallible>(resp))
        });
        let mut req = Request::new(Body::default());
        *req.uri_mut() = target.parse().unwrap();
        if let Some(host) = preset {
            req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static(host));
        }
        let resp = crate::block_on(super::send(&transport, req, 1024)).unwrap();
        Some(String::from_utf8(resp.body().bytes().to_vec()).unwrap()).filter(|host| !host.is_empty())
    }

    /// RFC 9110 section 7.2: a client sends `Host`. A target in the same process has no host, so it is `localhost`.
    #[test]
    fn a_request_carries_the_host_of_its_target() {
        assert_eq!(host_sent("/products", None).as_deref(), Some("localhost"));
        assert_eq!(host_sent("https://shop.example/products", None).as_deref(), Some("shop.example"));
        assert_eq!(host_sent("http://buyer@shop.example:8080/products", None).as_deref(), Some("shop.example:8080"));
        assert_eq!(
            host_sent("/products", Some("admin.example")).as_deref(),
            Some("admin.example"),
            "a `Host` set stays"
        );
    }
}
