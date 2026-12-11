//! The client's side of a transport: any tower `Service` of `http` requests.

use std::borrow::Cow;
use std::future::Future;

use tower_service::Service;

use crate::transport::{MaybeSend, MaybeSync, Pending};
use crate::{Body, ClientError, Request, Response};

/// Marks a request of an operation whose description declares the `Idempotency-Key` header: the server runs it once per
/// key, so `IdempotentOnly` lets a retry send it again.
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
    fn call(&self, req: Request) -> Pending<'static, Result<Response, BoxError>>;

    /// Returns the name of the type of the transport.
    fn name(&self) -> &'static str;
}

impl<T: Transport> Erased for T {
    fn call(&self, req: Request) -> Pending<'static, Result<Response, BoxError>> {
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
    type Future = Pending<'static, Result<Response, BoxError>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), BoxError>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request) -> Self::Future {
        self.0.call(req)
    }
}

/// Returns the failure of a service as the client reports it.
pub(crate) fn failed(e: impl Into<BoxError>) -> ClientError {
    let e: Box<dyn std::error::Error> = e.into();
    ClientError::transport(e)
}

/// Sends `req` through a clone of `transport` and returns once the head of the response is in. Its body may still be
/// to come.
pub fn send_streaming<T: Transport>(
    transport: &T,
    req: Request,
) -> impl Future<Output = Result<Response, ClientError>> + MaybeSend + use<T> {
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

/// `IntoArg<Params>` of the `plain` builder of `Params` with every required value, of these types, set: a client call
/// accepts it without `build`.
#[doc(hidden)]
#[macro_export]
macro_rules! built_arg {
    ($($given:ty),*) => {
        impl<'a> $crate::__private::IntoArg<'a, Params> for builders::Params<$($crate::Set<$given>),*> {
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
