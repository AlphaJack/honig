//! A request passes these steps in order. A step that rejects the request ends it. From step 2 on, a rejection goes
//! out through `error_response`:
//!
//! 1. Outer layers. The layers that you add around the server run on every request, also for an unknown path.
//!    A rejection of such a layer has the body that the layer writes.
//! 2. Routing. The server matches the path and the method to an operation. It rejects an undeclared path with
//!    404 and an undeclared method with 405. A `HEAD` uses the `GET` of its path and gets its headers without the
//!    body.
//! 3. Credentials. The server calls the `verify_` method of the `Api` for each scheme in the `security` of the
//!    operation. It rejects with 401 when no requirement is present or a credential is not valid, and with 403 when
//!    a scope is missing. The alternative that passed is a [`SatisfiedSecurity`].
//! 4. Operation layers. The layers of [`Server::operation_layer`] run in the order that you add them. The first
//!    one is the outermost. Each gets an [`OperationRequest`]: the generated `Operation`, the credentials
//!    ([`Presents`]) and the [`SatisfiedSecurity`] alternative. The body is not consumed yet, so a rejected request never
//!    consumes its body. [`read_body`] buffers it for a layer that needs it. A layer rejects with an `ApiError`.
//! 5. Body. The server rejects with 406 when `Accept` matches no media type of the response. It buffers the body
//!    up to `max_body_bytes` and rejects a larger one with 413. An operation that streams its body is not buffered.
//! 6. Decoding. The server decodes the parameters and the body and parses each value into its type. It rejects a
//!    value that does not fit with 400 and a `Content-Type` that the operation does not declare with 415.
//! 7. Handler. Your method of the `Api` runs with the decoded parameters.
//! 8. Response. The server encodes the response of the handler and records its status on the span of the request.
//!    The response then passes the layers again, the innermost first.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use tower_layer::{Identity, Layer, Stack};
use tower_service::Service;

use crate::request_body::{Drains, unread};
use crate::server::conditional::Conditions;
use crate::server::event::Event;
use crate::server::operation_request::OperationRequest;
use crate::server::range::Ranges;
use crate::server::route::Spans;
use crate::server::serve::{Call, Config, MatchedOperation, accept_of, challenge, for_method};
use crate::trace_context::Remote;
use crate::{
    ApiError, Body, RejectedRequest, Rejection, Request, Response, SatisfiedSecurity, auth::Requirement, auth::Scheme,
    message::split_uri, server::auth::Verdict,
};

/// A boxed future the server's services return. It is the one `futures_util` names.
pub use futures_util::future::BoxFuture;

/// What generated code implements for an API or for one of its webhooks. That is routing and the operations.
pub trait Operations: Send + Sync + 'static {
    /// What a `verify_` method found for one scheme: the generated `SchemeValue`, one variant per scheme.
    type Value: Clone + Send + Sync + 'static;

    /// The generated `Operation`: one variant per operation.
    type Operation: crate::Operation;

    /// Returns the operation that a request reaches from its method and path, without the query. Otherwise 404 or 405.
    ///
    /// # Errors
    /// No operation matches the request.
    fn route(&self, method: &str, path: &str) -> Result<(Self::Operation, Spans), Rejection>;

    /// Returns how the API answers a request that the server rejects: the `error_response` of the generated `Api`.
    fn error_renderer(&self) -> fn(RejectedRequest<Self::Operation>) -> Response;

    /// Checks the credential that a request presented for `scheme` with the `verify_` method of the `Api` for it.
    /// `None`: the credential is not valid.
    fn verify<'r>(
        &'r self,
        scheme: &'static str,
        credential: &'r str,
        request: &'r Request,
    ) -> BoxFuture<'r, Result<Verdict<Self::Value>, ApiError>>;

    /// Serves a request that [`Operations::route`] found an operation for. `call` carries the alternative that passed
    /// and what the `verify_` methods found if one did. Each operation gets what its `security` asks for.
    fn call(
        self: Arc<Self>,
        request: Request,
        call: Call<Option<SatisfiedSecurity<Self::Value>>, Self::Operation>,
    ) -> BoxFuture<'static, Response>;
}

/// The credentials a request presented.
///
/// A request in your layers and a handler's [`Context`](crate::Context) both carry them. The generated
/// `server::credentials` returns them typed.
pub trait Presents: crate::sealed::Sealed {
    /// Returns credentials of every satisfied security requirement with their scheme. The generated
    /// `server::credentials` returns them typed.
    #[doc(hidden)]
    fn credentials(&self) -> &[(Scheme, String)];

    /// Returns the credentials the request presented by the kind of their scheme, for a layer meant for any API. A
    /// layer for one API matches the generated `server::credentials` instead: one variant per scheme of the
    /// description.
    fn presented(&self) -> Vec<crate::auth::Presented<'_>> {
        self.credentials().iter().map(|(scheme, value)| crate::auth::Presented::of(*scheme, value)).collect()
    }
}

impl<Id> crate::sealed::Sealed for crate::Context<Id> {}

impl<Id> Presents for crate::Context<Id> {
    fn credentials(&self) -> &[(Scheme, String)] {
        &self.auth
    }
}

impl<Id, V> crate::sealed::Sealed for OperationRequest<Id, V> {}

impl<Id, V> Presents for OperationRequest<Id, V> {
    fn credentials(&self) -> &[(Scheme, String)] {
        &self.matched.satisfied.auth
    }
}

/// Returns the body of a request in a layer, buffered whole on the first call.
///
/// It buffers up to `max_body_bytes` and answers `413` past it. The operation then decodes the same bytes and buffers
/// nothing again. A layer that verifies a signature over the body (a webhook HMAC) buffers it here. A layer that does
/// not call it never consumes the body.
///
/// # Errors
/// The body is larger than `max_body_bytes` (413) or does not arrive (400). Return the error from your layer.
pub async fn read_body<Id, V>(req: &mut OperationRequest<Id, V>) -> Result<&[u8], ApiError> {
    let limit = req.matched.body_limit;
    if let Err(e) = req.body_mut().buffer(limit).await {
        return Err(Rejection::unread_body(e, limit).into_error());
    }
    Ok(req.body().bytes())
}

/// What the router and the operations share.
struct Shared<O: Operations> {
    ops: Arc<O>,
    config: Arc<Config<O::Operation>>,
    drains: Drains,
}

/// The server of an API: its operations with the tower layers between routing and each operation.
///
/// The generated `api::Server::new(api)` starts one. Layers run in the order in which they are added. The first one is
/// the outermost, as with the `ServiceBuilder` of tower.
///
/// Each layer is a tower `Service` of `http::Request<Body>`. It answers with a [`Response`] or with an error that
/// becomes an [`ApiError`]. That error goes out in the error schema that the description declares. Generic tower
/// layers such as `Timeout`, `LoadShed` and `ConcurrencyLimit` fit too. Their `BoxError` becomes a `503`.
pub struct Server<O: Operations, L = Identity> {
    ops: O,
    layer: L,
    config: Config<O::Operation>,
}

impl<O: Operations, L> std::fmt::Debug for Server<O, L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("config", &self.config).finish_non_exhaustive()
    }
}

impl<O: Operations> Server<O> {
    /// Creates a server for `ops` without layers: requests reach each operation as they are routed. The generated
    /// `api::Server::new` passes your `Arc<impl Api>` here.
    pub fn new(ops: impl Into<O>) -> Self {
        let ops = ops.into();
        let config = Config { errors: ops.error_renderer(), ..Config::default() };
        Self { ops, layer: Identity::new(), config }
    }
}

impl<O: Operations, L> Server<O, L> {
    /// Adds a tower layer between routing and the operations.
    ///
    /// Each layer runs inside the ones added before it, so the first one added runs first, as with the
    /// `ServiceBuilder` of tower. Pass one `ServiceBuilder` to read the order top to bottom.
    ///
    /// A layer added here and a layer around the server differ:
    ///
    /// | Layer | Scope | Available context | Error response | Typical uses |
    /// |---|---|---|---|---|
    /// | `operation_layer` | Requests whose operation was found and whose credentials passed, the handshake of a WebSocket included | The operation, the credentials and the [`SatisfiedSecurity`] alternative, in an [`OperationRequest`] | Through `error_response` | Limits per sender, permissions, signatures and timeouts |
    /// | A layer around the server | Every request, also to unknown paths | No operation yet | The body that the layer writes, unless it builds it with [`Server::errors`] | CORS, compression and request IDs |
    pub fn operation_layer<T>(self, layer: T) -> Server<O, Stack<T, L>> {
        let Self { ops, layer: outer, config } = self;
        Server { ops, layer: Stack::new(layer, outer), config }
    }

    /// Sets the largest request body in bytes that the server buffers. Larger ones get `413`. Default: 16 MiB.
    ///
    /// The limit is a setting of the server and not a layer outside it, such as `RequestBodyLimitLayer` of
    /// tower-http:
    ///
    /// - The server buffers the body itself to decode it. It keeps the body in memory. So it needs a limit even with
    ///   no layer around it.
    /// - A streamed [`Blob`](crate::Blob) fails the chunk that goes past the limit. The handler gets that error, and
    ///   `?` answers `413` through `error_response`.
    /// - [`read_body`] in a layer buffers up to the same limit. A layer that verifies a signature over the body and the
    ///   operation that decodes it agree on one number.
    ///
    /// A layer outside can only lower the limit. It rejects a request early when its `Content-Length` is too large. Its
    /// answer then has its own body. Map that answer to the error schema with [`Server::errors`].
    ///
    /// A body without `Content-Length` that such a layer cuts off fails while the server receives it. The server sees
    /// a broken body and answers `400`, not `413`.
    #[must_use]
    pub fn max_body_bytes(mut self, limit: usize) -> Self {
        self.config.max_body_bytes = limit;
        self
    }

    /// Sets the largest request body in bytes of `operation`, in place of [`Server::max_body_bytes`].
    ///
    /// An upload takes megabytes where the rest of the API takes kilobytes. A small limit on each small body bounds
    /// what the server buffers while it receives many at once: a body past it gets `413` and is never buffered past it.
    #[must_use]
    pub fn max_body_bytes_for(mut self, operation: O::Operation, limit: usize) -> Self {
        self.config.body_limits.retain(|(id, _)| *id != operation);
        self.config.body_limits.push((operation, limit));
        self
    }

    /// Sets when each WebSocket pings a quiet client, in place of [`Keepalive::default`](crate::websocket::Keepalive::default).
    #[cfg(feature = "websocket")]
    #[must_use]
    pub const fn keepalive(mut self, keepalive: crate::websocket::Keepalive) -> Self {
        self.config.keepalive = keepalive;
        self
    }

    /// Limits the time of each `pattern` match while the server handles a request: its decoding, your layers and your
    /// handler. A match that runs longer rejects its value with `400`, as a value that breaks the pattern is rejected.
    /// Without it a match has no limit.
    ///
    /// A pattern with a backreference, or with a repeat of more than about 100 inside a repeat, can take seconds on a
    /// short text. Set the limit when a client you do not trust sends text that such a pattern checks.
    #[cfg(feature = "pattern")]
    #[must_use]
    pub const fn max_pattern_time(mut self, limit: std::time::Duration) -> Self {
        self.config.max_pattern_time = Some(limit);
        self
    }

    /// Returns the error responses of the description for a layer outside the server, such as a timeout, a body limit
    /// or an IP flood guard. Such a layer then answers in the same error schema as the operations.
    #[must_use]
    pub fn errors(&self) -> ErrorResponses<O::Operation> {
        ErrorResponses { config: self.config.clone() }
    }

    /// Returns the server as a tower `Service` over `http` requests. It routes a path with or without the base path of
    /// the description. hyper serves it through `hyper_util::service::TowerToHyperService`. Under axum, make it the
    /// router's `fallback_service`. Beside other APIs or the routes of a web app, give it its base path with
    /// `nest_service` instead: a path below it that the description does not declare gets the `404` of the API, in its
    /// error schema and in the span of a request.
    pub fn into_service(self) -> ApiService<O, L::Service>
    where
        L: Layer<Endpoint<O>>,
        L::Service: Service<OperationRequest<O::Operation, O::Value>, Response = Response> + Clone + Send + 'static,
        <L::Service as Service<OperationRequest<O::Operation, O::Value>>>::Error:
            Into<Box<dyn std::error::Error + Send + Sync>>,
        <L::Service as Service<OperationRequest<O::Operation, O::Value>>>::Future: Send + 'static,
    {
        let shared =
            Arc::new(Shared { ops: Arc::new(self.ops), config: Arc::new(self.config), drains: Drains::default() });
        let stack = self.layer.layer(Endpoint { shared: Arc::clone(&shared) });
        ApiService { shared, stack }
    }
}

/// The error responses of the server: they go through `error_response` as the server's own rejections do.
/// [`Server::errors`] returns this.
///
/// A layer outside the server answers with a status and its own body. Examples are `TimeoutLayer` and
/// `RequestBodyLimitLayer` of tower-http and `tower_governor`. Map such a response through
/// [`ErrorResponses::response`]. Clients then decode it as their typed error.
#[derive(Clone, Debug)]
pub struct ErrorResponses<Id> {
    config: Config<Id>,
}

impl<Id: crate::Operation> ErrorResponses<Id> {
    /// Returns the response for `status` through your `error_response`, as for a request that no operation matched.
    /// Without one it is RFC 9457 `problem+json`.
    #[must_use]
    pub fn response(&self, status: http::StatusCode, detail: impl Into<String>) -> Response {
        self.config.reject(None, Rejection::Layer(ApiError::detailed(status, detail)), None)
    }
}

/// The operation at the end of your layers.
///
/// It buffers the body, decodes it into its types, runs your handler and encodes its response. It gets the [`SatisfiedSecurity`]
/// alternative that the server put in the request's extensions.
pub struct Endpoint<O: Operations> {
    shared: Arc<Shared<O>>,
}

impl<O: Operations> Clone for Endpoint<O> {
    fn clone(&self) -> Self {
        Self { shared: Arc::clone(&self.shared) }
    }
}

impl<O: Operations> std::fmt::Debug for Endpoint<O> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Endpoint")
    }
}

impl<O: Operations> Service<OperationRequest<O::Operation, O::Value>> for Endpoint<O> {
    type Response = Response;
    type Error = ApiError;
    type Future = CatchUnwind;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> Poll<Result<(), ApiError>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: OperationRequest<O::Operation, O::Value>) -> Self::Future {
        let OperationRequest { request, operation, passed: security, matched } = req;
        let event = matched.event.clone();
        let call = Call { config: Arc::clone(&self.shared.config), operation, security, event: event.clone(), matched };
        CatchUnwind { fut: Arc::clone(&self.shared.ops).call(request, call), event }
    }
}

/// The future of the endpoint at the end of your layers: the response of the operation. A handler that panics answers 500 in the error schema:
/// the panic is an event in the span, not in the body.
pub struct CatchUnwind {
    fut: BoxFuture<'static, Response>,
    event: Event,
}

impl std::fmt::Debug for CatchUnwind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CatchUnwind")
    }
}

impl Future for CatchUnwind {
    type Output = Result<Response, ApiError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        let fut = &mut self.fut;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fut.as_mut().poll(cx))) {
            Ok(Poll::Ready(resp)) => Poll::Ready(Ok(resp)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(payload) => {
                let message = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "a panic without a message".to_owned());
                self.event.panicked(&message);
                Poll::Ready(Err(ApiError::detailed(http::StatusCode::INTERNAL_SERVER_ERROR, "the operation panicked")))
            }
        }
    }
}

/// The server as a tower `Service`: what [`Server::into_service`] returns.
pub struct ApiService<O: Operations, S> {
    shared: Arc<Shared<O>>,
    stack: S,
}

impl<O: Operations, S: Clone> Clone for ApiService<O, S> {
    fn clone(&self) -> Self {
        Self { shared: Arc::clone(&self.shared), stack: self.stack.clone() }
    }
}

impl<O: Operations, S> std::fmt::Debug for ApiService<O, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiService").field("config", &self.shared.config).finish_non_exhaustive()
    }
}

impl<O, S> ApiService<O, S>
where
    O: Operations,
    S: Service<OperationRequest<O::Operation, O::Value>, Response = Response> + Clone + Send + 'static,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    S::Future: Send + 'static,
{
    /// Serves a request in the types of Honig without a framework. A generated client also sends to the
    /// service itself: `api::Client::new("", server.into_service())?` runs both in memory.
    pub fn handle(&self, req: Request) -> BoxFuture<'static, Response> {
        let (head, body) = req.into_parts();
        Box::pin(respond(Arc::clone(&self.shared), self.stack.clone(), head, body))
    }
}

impl<O, S, B> Service<http::Request<B>> for ApiService<O, S>
where
    O: Operations,
    S: Service<OperationRequest<O::Operation, O::Value>, Response = Response> + Clone + Send + 'static,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    S::Future: Send + 'static,
    B: http_body::Body<Data = bytes::Bytes> + Send + Unpin + 'static,
    B::Error: std::fmt::Display,
{
    type Response = Response;
    type Error = Infallible;
    type Future = BoxFuture<'static, Result<Self::Response, Infallible>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: http::Request<B>) -> Self::Future {
        let (head, body) = req.into_parts();
        let config = &self.shared.config;
        if head.version == http::Version::HTTP_11 && !has_one_host(&head) {
            return Box::pin(std::future::ready(Ok(config.unrouted(&head, Rejection::InvalidHost))));
        }
        // Over HTTP/1 a body past the limit is read on for a while, so the client reads the 413 and not a broken pipe.
        let http1 = head.version < http::Version::HTTP_2;
        // A request without a body (a `GET`) gets no slot for one.
        let body = if http_body::Body::is_end_stream(&body) {
            Body::default()
        } else {
            Body::stream(unread(body, &head.headers, config.max_body_bytes, http1.then_some(&self.shared.drains)))
        };
        // The future of `respond` is made here, so the boxed future stores it alone and not also what it consumed.
        let served = respond(Arc::clone(&self.shared), self.stack.clone(), head, body);
        Box::pin(futures_util::FutureExt::map(served, move |mut resp| {
            if http1 && resp.status() == http::StatusCode::PAYLOAD_TOO_LARGE {
                resp.headers_mut().insert(http::header::CONNECTION, http::HeaderValue::from_static("close"));
            }
            Ok(resp)
        }))
    }
}

/// Returns route, check credentials and run the layers and the operation, in the span of the request.
#[expect(
    clippy::manual_async_fn,
    reason = "a block and not an `async fn`: the arguments are not copied into the future a second time"
)]
fn respond<O, S>(
    shared: Arc<Shared<O>>,
    stack: S,
    head: http::request::Parts,
    body: Body,
) -> impl Future<Output = Response>
where
    O: Operations,
    S: Service<OperationRequest<O::Operation, O::Value>, Response = Response>,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    async move {
        let config = &shared.config;
        let (path, raw_query) = split_uri(&head.uri);
        // `*` or the authority of a `CONNECT` (RFC 9112 section 3.2): no path to route. A URI is ASCII (RFC 3986
        // section 2).
        let connect = head.uri.scheme().is_none() && head.uri.authority().is_some();
        if !path.starts_with('/') || connect || !path.is_ascii() || !raw_query.is_ascii() {
            return config.unrouted(&head, Rejection::InvalidTarget);
        }
        let (operation, spans) = match shared.ops.route(head.method.as_str(), path) {
            Ok(routed) => routed,
            Err(rejection) => return config.unrouted(&head, rejection),
        };
        let op = crate::Operation::op(operation);
        let method = head.method.clone();
        let event = Event::new(Some(op), &method);
        Remote::of(&head.headers).adopt(event.span());
        #[cfg(feature = "websocket")]
        if op.socket && !crate::websocket::handshake::origin_allowed(&head) {
            return refused(config, operation, &method, &event, Rejection::ForeignOrigin, accept_of(&head.headers));
        }
        let Some(mut satisfied) = crate::server::auth::check_auth(&head.headers, raw_query, op.security) else {
            return refused(config, operation, &method, &event, Rejection::Unauthorized, accept_of(&head.headers));
        };
        // The head moves into the layers. A refusal renders by `Accept` alone (a shared buffer and not a copy).
        let accept = accept_of(&head.headers);
        // The body of a handshake can be the client's frames for as long as the socket is open.
        #[cfg(feature = "websocket")]
        let frames = op.socket && crate::websocket::handshake::body_is_frames(&head);
        #[cfg(not(feature = "websocket"))]
        let frames = false;
        let uri = head.uri.clone();
        let conditions = Conditions::of(&head);
        let ranges = Ranges::of(&head, op.ranges);
        // In a block, so the request has no place in the future once it moved into `through`.
        let through = {
            let req = Request::from_parts(head, body);
            let (passed, alternative) = if op.security.is_empty() {
                (None, &[][..])
            } else {
                // The checks run in the span of the request, as the layers and the handler do.
                let checks = authorize(&*shared.ops, &req, op.security, &satisfied.auth);
                match tracing::Instrument::instrument(checks, event.span().clone()).await {
                    Ok(passed) => passed,
                    Err(rejection) => return refused(config, operation, &method, &event, rejection, accept),
                }
            };
            satisfied.keep(alternative);
            event.security(&satisfied);
            let body_limit = if frames { usize::MAX } else { config.body_limit(operation) };
            // The body was left unread under the limit of the server, before its operation was known.
            if body_limit != config.max_body_bytes {
                req.body().limit(body_limit);
            }
            let matched = MatchedOperation { satisfied, body_limit, uri, spans, event: event.clone() };
            let request = OperationRequest { request: req, operation, passed, matched };
            Through { span: event.span().clone(), step: Step::Ready { service: stack, request } }
        };
        #[cfg(feature = "pattern")]
        let through = crate::pattern_time::limited(config.max_pattern_time, through);
        let mut resp = match through.await.map_err(ApiError::of_layer) {
            Ok(resp) => ranges.answer(conditions.answer(resp)),
            Err(e) => return refused(config, operation, &method, &event, Rejection::Layer(e), accept),
        };
        // Every 401 carries a challenge (RFC 9110 section 15.5.2): a refusal of the server, of a layer or of a handler.
        challenge(&mut resp, op.security);
        event.finish(for_method(&method, Some(op), resp))
    }
}

pin_project_lite::pin_project! {
    /// Your layers and the operation serving a request, in the span of the request. It enters the span on each poll
    /// itself: `Instrumented` around it would move the whole future once more for each request.
    struct Through<S, R>
    where
        S: Service<R>,
    {
        span: tracing::Span,
        #[pin]
        step: Step<S, R>,
    }

    impl<S, R> PinnedDrop for Through<S, R>
    where
        S: Service<R>,
    {
        fn drop(this: Pin<&mut Self>) {
            let mut this = this.project();
            // The future of your layers drops in the span, as their poll runs in it.
            let _entered = this.span.enter();
            this.step.set(Step::Moving);
        }
    }
}

pin_project_lite::pin_project! {
    /// The service and the request until the service is ready, then the future of its call alone. An `async` block
    /// would keep the request beside that future.
    #[project = StepNow]
    #[project_replace = StepWas]
    enum Step<S, R>
    where
        S: Service<R>,
    {
        Ready { service: S, request: R },
        Moving,
        Called { #[pin] call: S::Future },
    }
}

impl<S: Service<R>, R> Future for Through<S, R> {
    type Output = Result<S::Response, S::Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let _entered = this.span.enter();
        let mut step = this.step;
        loop {
            match step.as_mut().project() {
                StepNow::Ready { service, .. } => {
                    if let Err(e) = std::task::ready!(service.poll_ready(cx)) {
                        return Poll::Ready(Err(e));
                    }
                    if let StepWas::Ready { mut service, request } = step.as_mut().project_replace(Step::Moving) {
                        let call = service.call(request);
                        step.set(Step::Called { call });
                    }
                }
                // Only between the two lines above, which a panic of `call` leaves.
                StepNow::Moving => return Poll::Pending,
                StepNow::Called { call } => return call.poll(cx),
            }
        }
    }
}

/// Returns whether an HTTP/1.1 request has one `Host` whose value is `uri-host [ ":" port ]` (RFC 9112 section 3.2).
/// An empty one stands only beside a target that carries the authority (RFC 9112 section 3.2.2).
fn has_one_host(head: &http::request::Parts) -> bool {
    let mut hosts = head.headers.get_all(http::header::HOST).iter();
    let (Some(host), None) = (hosts.next(), hosts.next()) else { return false };
    let host = host.as_bytes();
    if host.is_empty() {
        return head.uri.authority().is_some();
    }
    let (name, port) = match host.strip_prefix(b"[") {
        Some(literal) => match literal.iter().position(|&b| b == b']') {
            Some(end) => (&literal[..end], &literal[end + 1..]),
            None => return false,
        },
        None => match host.iter().position(|&b| b == b':') {
            Some(colon) => (&host[..colon], &host[colon..]),
            None => (host, &[][..]),
        },
    };
    let port_is_digits = port.is_empty() || port.strip_prefix(b":").is_some_and(|p| p.iter().all(u8::is_ascii_digit));
    let name_is_host = if host.starts_with(b"[") { is_ip_literal(name) } else { is_reg_name(name) };
    port_is_digits && name_is_host
}

/// Returns whether `name` is a registered name or an IPv4 address: unreserved characters, sub-delimiters and
/// percent-encoded octets (RFC 3986 section 3.2.2).
fn is_reg_name(name: &[u8]) -> bool {
    let mut bytes = name.iter();
    while let Some(&b) = bytes.next() {
        let valid = match b {
            b'%' => bytes.next().is_some_and(u8::is_ascii_hexdigit) && bytes.next().is_some_and(u8::is_ascii_hexdigit),
            _ => is_host_char(b),
        };
        if !valid {
            return false;
        }
    }
    true
}

/// Returns whether `b` is an unreserved character or a sub-delimiter (RFC 3986 section 2).
fn is_host_char(b: u8) -> bool {
    HOST_CHARS[usize::from(b)]
}

/// The unreserved characters and sub-delimiters by byte: every request checks each byte of its `Host`.
static HOST_CHARS: [bool; 256] = {
    let mut table = [false; 256];
    let mut c: u8 = 0;
    loop {
        table[c as usize] = c.is_ascii_alphanumeric()
            || matches!(
                c,
                b'-' | b'.' | b'_' | b'~' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'='
            );
        if c == u8::MAX {
            break table;
        }
        c += 1;
    }
};

/// Returns whether `literal`, the text between the brackets, is an IPv6 address or an `IPvFuture` (RFC 3986 section
/// 3.2.2).
fn is_ip_literal(literal: &[u8]) -> bool {
    let future = literal.strip_prefix(b"v").or_else(|| literal.strip_prefix(b"V")).and_then(|rest| {
        let dot = rest.iter().position(|&b| b == b'.')?;
        let (version, address) = (&rest[..dot], &rest[dot + 1..]);
        let address_is_valid = address.iter().all(|&b| b == b':' || is_host_char(b));
        Some(
            !version.is_empty() && version.iter().all(u8::is_ascii_hexdigit) && !address.is_empty() && address_is_valid,
        )
    });
    future.unwrap_or_else(|| std::str::from_utf8(literal).is_ok_and(|text| text.parse::<std::net::Ipv6Addr>().is_ok()))
}

/// Returns the answer to a request that its credentials did not let through, and records why on its span.
fn refused<Id: crate::Operation>(
    config: &Config<Id>,
    operation: Id,
    method: &http::Method,
    event: &Event,
    rejection: Rejection,
    accept: Option<http::HeaderValue>,
) -> Response {
    let op = operation.op();
    event.fail(&rejection);
    let mut resp = event.span().in_scope(|| config.reject(Some(operation), rejection, accept));
    challenge(&mut resp, op.security);
    event.finish(for_method(method, Some(op), resp))
}

/// Returns who sent the request: the first alternative of `requirements` whose every scheme the `Api` accepts and whose
/// scopes its credentials grant, with the value of each of its schemes. `None` when no alternative passes but an empty
/// one (`{}`) lets an anonymous request in. A credential that the `Api` rejects never falls back to anonymous.
///
/// # Errors
/// - 401 when no alternative passes.
/// - 403 when one would pass but its credentials lack a scope.
/// - The `Err` of a `verify_` method as it is.
async fn authorize<'r, O: Operations>(
    ops: &O,
    req: &Request,
    requirements: &'r [&'r [Requirement]],
    presented: &[(Scheme, String)],
) -> Result<(Option<SatisfiedSecurity<O::Value>>, &'r [Requirement]), Rejection> {
    if requirements.is_empty() {
        return Ok((None, &[]));
    }
    let mut verified: Vec<(&'static str, Verdict<O::Value>)> = Vec::new();
    // The scopes of the first alternative whose credentials pass but lack one: a 403 names them.
    let (mut refused, mut lacking) = (false, None::<(Scheme, &[&'static str], Vec<&'static str>)>);
    'alternative: for (alternative, alt) in requirements.iter().enumerate().filter(|(_, alt)| !alt.is_empty()) {
        let mut values = Vec::with_capacity(alt.len());
        for (scheme, required) in *alt {
            let name = scheme.name();
            let Some((_, credential)) = presented.iter().find(|(s, _)| s.name() == name) else {
                continue 'alternative;
            };
            let at = match verified.iter().position(|(n, _)| *n == name) {
                Some(at) => at,
                None => {
                    let verdict = ops.verify(name, credential, req).await.map_err(Rejection::Layer)?;
                    verified.push((name, verdict));
                    verified.len() - 1
                }
            };
            match &verified[at].1 {
                None => {
                    refused = true;
                    continue 'alternative;
                }
                Some(v) if !required.iter().all(|s| v.scopes.contains(s)) => {
                    let missing = required.iter().copied().filter(|s| !v.scopes.contains(s)).collect();
                    lacking.get_or_insert((*scheme, required, missing));
                    continue 'alternative;
                }
                Some(v) => values.push(v.value.clone()),
            }
        }
        return Ok((Some(SatisfiedSecurity { alternative, values }), alt));
    }
    if let Some((scheme, required, missing)) = lacking {
        return Err(Rejection::Layer(insufficient_scope(scheme, required, &missing)));
    }
    if !refused && requirements.iter().any(|alt| alt.is_empty()) {
        return Ok((None, &[]));
    }
    Err(Rejection::Unauthorized)
}

/// Returns the `403` of credentials of `scheme` that lack the scopes `missing` of the `required` ones. For a bearer
/// token its challenge names the scopes that the token needs (RFC 6750 section 3), unless one is no valid header
/// text. Other schemes have no such challenge.
fn insufficient_scope(scheme: Scheme, required: &[&str], missing: &[&str]) -> ApiError {
    let names: Vec<String> = missing.iter().map(|s| format!("`{s}`")).collect();
    let message = format!("the credentials lack some required scopes: {}", names.join(", "));
    let error = ApiError::detailed(http::StatusCode::FORBIDDEN, message);
    if !matches!(scheme, Scheme::Bearer(_)) {
        return error;
    }
    let challenge = format!("Bearer error=\"insufficient_scope\", scope=\"{}\"", required.join(" "));
    let challenge = http::HeaderValue::from_str(&challenge)
        .unwrap_or_else(|_| http::HeaderValue::from_static("Bearer error=\"insufficient_scope\""));
    error.with_header(http::header::WWW_AUTHENTICATE, challenge)
}

#[cfg(test)]
mod tests {
    use crate::ApiError;
    use crate::auth::{KeyIn, Scheme};

    #[test]
    fn only_a_bearer_token_gets_the_challenge_of_a_missing_scope() {
        let challenge = |scheme| super::insufficient_scope(scheme, &["staff"], &["staff"]).headers;
        let bearer = challenge(Scheme::Bearer("token"));
        assert_eq!(bearer[http::header::WWW_AUTHENTICATE], "Bearer error=\"insufficient_scope\", scope=\"staff\"");
        let key = challenge(Scheme::ApiKey("apiKey", KeyIn::Header, "X-API-Key"));
        assert!(key.get(http::header::WWW_AUTHENTICATE).is_none(), "RFC 6750 defines the challenge for bearer tokens");
    }

    #[test]
    fn a_layers_boxed_error_is_503_unless_it_is_an_api_error() {
        let own: Box<dyn std::error::Error + Send + Sync> =
            ApiError::detailed(http::StatusCode::TOO_MANY_REQUESTS, "slow down").into();
        assert_eq!(ApiError::of_layer(own).status, 429, "a later layer's refusal passes through");
        let elapsed: Box<dyn std::error::Error + Send + Sync> = "request timed out".into();
        let e = ApiError::of_layer(elapsed);
        assert_eq!((e.status.as_u16(), e.detail.as_deref()), (503, Some("request timed out")));
    }

    /// A percent sign in a host name starts two hex digits.
    #[test]
    fn a_percent_in_a_host_name_takes_two_hex_digits() {
        assert!(super::is_reg_name(b"a%41b"));
        assert!(!super::is_reg_name(b"%ag"));
    }

    /// An IP literal is an IPv6 address or an `IPvFuture`: a hex version, a dot and an address that is not empty.
    #[test]
    fn an_ip_literal_is_ipv6_or_ipvfuture() {
        assert!(super::is_ip_literal(b"::1"));
        assert!(super::is_ip_literal(b"vF.a:b"));
        assert!(!super::is_ip_literal(b"zz"));
        assert!(!super::is_ip_literal(b"v.a"), "no version");
        assert!(!super::is_ip_literal(b"vG.a"), "a version that is not hex");
        assert!(!super::is_ip_literal(b"vF."), "no address");
    }
}
