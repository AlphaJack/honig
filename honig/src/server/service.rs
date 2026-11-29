//! A request passes these steps in order. A step that refuses the request ends it. From step 2 on, a refusal goes
//! out in the error schema of the description:
//!
//! 1. Outer layers. The layers that you add around the server run on every request, also for an unknown path.
//!    A refusal of such a layer has the body that the layer writes.
//! 2. Routing. The server matches the path and the method to an operation. It refuses an undeclared path with
//!    404 and an undeclared method with 405. A `HEAD` uses the `GET` of its path and gets its headers without the
//!    body.
//! 3. Credentials. The server calls the `verify_` method of the `Api` for each scheme in the `security` of the
//!    operation. It refuses with 401 when no requirement is present or a credential is not valid, and with 403 when
//!    a scope is missing. The alternative that passed goes in the extensions ([`Passed`]).
//! 4. Operation layers. The layers of [`Server::operation_layer`] run in the order that you add them. The first
//!    one is the outermost. The extensions contain the generated `Operation`, the `RequestEvent`, the credentials
//!    ([`Secured`]) and the [`Passed`] alternative. The body is not consumed yet, so a refused request never
//!    consumes its body. [`read_body`] buffers it for a layer that needs it. A layer refuses with an `ApiError`.
//! 5. Body. The server buffers the body up to `max_body_bytes` and refuses a larger one with 413. An operation
//!    that streams its body skips this step.
//! 6. Decoding. The server decodes the parameters and the body and parses each value into its type. It refuses a
//!    value that does not fit with 400 and a `Content-Type` that the operation does not declare with 415.
//! 7. Handler. Your method of the `Api` runs with the decoded parameters.
//! 8. Response. The server encodes the response of the handler and puts the wide event in its extensions. The
//!    response then passes the layers again, the innermost first.

use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;
use std::task::Poll;

use tower_layer::{Identity, Layer, Stack};
use tower_service::Service;

use crate::server::adapter::unread;
use crate::server::conditional::Conditions;
use crate::server::operation::{Op, ProblemSchemas};
use crate::server::range::Ranges;
use crate::server::route::Spans;
use crate::server::serve::{Call, Config, challenge, for_method};
use crate::trace_context::Remote;
use crate::{
    ApiError, Body, Passed, Reason, Rejection, Request, RequestEvent, Response, Verified, auth::Requirement,
    auth::Scheme, server::auth::SatisfiedSecurity,
};

/// A boxed future the server's services return. It is the one `futures_util` names.
pub use futures_util::future::BoxFuture;

/// What generated code implements for an API or for one of its webhooks. That is routing and the operations.
pub trait Operations: Send + Sync + 'static {
    /// What a `verify_` method found for one scheme: the generated `SchemeValue`, one variant per scheme.
    type Value: Clone + Send + Sync + 'static;

    /// The generated `Operation`: one variant per operation.
    type Operation: crate::Operation;

    /// Returns the path templates for a framework that routes first (axum). Each one alone and under each base path.
    fn paths(&self) -> &'static [&'static str];

    /// Returns the operation that a request reaches from its method and target (path and query). Otherwise 404 or 405.
    ///
    /// # Errors
    /// No operation matches the request.
    fn route(&self, method: &str, target: &str) -> Result<(Self::Operation, Spans), Reason>;

    /// Returns the error schemas that the description declares for a request that no operation matches.
    fn errors(&self) -> ProblemSchemas;

    /// Returns how the API answers a request that the server refuses: the `error_response` of the generated `Api`.
    fn error_response(&self) -> fn(Rejection<Self::Operation>) -> Response;

    /// Checks the credential that a request presented for `scheme` with the `verify_` method of the `Api` for it.
    /// `None`: the credential is not valid.
    fn verify<'r>(
        &'r self,
        scheme: &'static str,
        credential: &'r str,
        request: &'r Request,
    ) -> BoxFuture<'r, Result<Option<Verified<Self::Value>>, ApiError>>;

    /// Serves a request that [`Operations::route`] found an operation for. `call` carries the alternative that passed
    /// and what the `verify_` methods found if one did. Each operation gets what its `security` asks for.
    fn call<'r>(
        &'r self,
        request: Request,
        call: Call<'r, Option<Passed<Self::Value>>, Self::Operation>,
    ) -> BoxFuture<'r, Response>;
}

/// The credentials a request presented.
///
/// A request in your layers and a handler's [`Context`](crate::Context) both carry them. The generated
/// `server::credentials` returns them typed.
pub trait Secured {
    /// Returns credentials of every satisfied security requirement with their scheme. The generated
    /// `server::credentials` returns them typed.
    #[doc(hidden)]
    fn credentials(&self) -> &[(Scheme, String)];

    /// Returns the credentials the request presented by the kind of their scheme, for a layer meant for any API. A
    /// layer for one API matches the generated `server::credentials` instead: one variant per scheme of the
    /// description.
    fn presented(&self) -> Vec<crate::Presented<'_>> {
        self.credentials().iter().map(|(scheme, value)| crate::Presented::of(*scheme, value)).collect()
    }
}

impl<Id> Secured for crate::Context<'_, Id> {
    fn credentials(&self) -> &[(Scheme, String)] {
        &self.auth
    }
}

impl Secured for Request {
    fn credentials(&self) -> &[(Scheme, String)] {
        self.extensions().get::<MatchedOperation>().map_or(&[], |r| &r.satisfied.auth)
    }
}

/// What the server found out about a request before your layers, in its extensions: the credentials that
/// [`Secured`] gives, the body limit of [`read_body`] and where the path variables are. A layer identifies the
/// operation by the generated `Operation` enum, also a layer for any API through the [`Operation`](crate::Operation)
/// trait. A name as text would invite a `match` that is not exhaustive:
///
/// ```compile_fail
/// let name = honig::MatchedOperation::name;
/// ```
#[derive(Debug, Clone)]
pub(crate) struct MatchedOperation {
    satisfied: SatisfiedSecurity,
    body_limit: usize,
    /// The target that was routed and where its path variables are: the operation reads them as routed.
    uri: http::Uri,
    spans: Spans,
}

/// Returns the body of a request in a layer, buffered whole on the first call.
///
/// It buffers up to `max_body_bytes` and answers `413` past it. The operation then decodes the same bytes and buffers
/// nothing again. A layer that verifies a signature over the body (a webhook HMAC) buffers it here. A layer that does
/// not call it never consumes the body.
///
/// # Errors
/// The body is larger than `max_body_bytes` (413) or does not arrive (400). Return the error from your layer.
pub async fn read_body(req: &mut Request) -> Result<&[u8], ApiError> {
    let limit = req.extensions().get::<MatchedOperation>().map_or(crate::reject::BODY_LIMIT, |r| r.body_limit);
    if let Some(unread) = req.body().chunks().take_source() {
        match unread.read_all(limit).await {
            Ok(bytes) => *req.body_mut() = Body::new(bytes),
            Err(e) => return Err(Reason::unread_body(e, limit).into()),
        }
    }
    Ok(req.body().bytes())
}

/// What the router and the operations share.
struct Shared<O: Operations> {
    ops: O,
    config: Config<O::Operation>,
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
        let config = Config { errors: Arc::new(ops.error_response()), ..Config::default() };
        Self { ops, layer: Identity::new(), config }
    }
}

impl<O: Operations, L> Server<O, L> {
    /// Adds a tower layer between routing and the operations.
    ///
    /// The layer goes inside the layers added before. The first one added is the outermost, as with the
    /// `ServiceBuilder` of tower. Pass one `ServiceBuilder` to see the order top to bottom.
    ///
    /// A layer added here and a layer on the axum `Router` that `into_router` returns differ:
    ///
    /// | | `operation_layer` | `Router::layer` of axum |
    /// |---|---|---|
    /// | Runs | After routing found the operation and its credentials passed | On every request, also to unknown paths |
    /// | Knows | The operation, the credentials and the [`Passed`] alternative, in the extensions | No operation yet |
    /// | Its errors | Go out in the error schema of the description | Go out with the body that the layer writes |
    /// | Fits | Limits per sender, permissions, signatures and timeouts | CORS, compression and request IDs |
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
    ///   `?` answers `413` in the error schema of the description.
    /// - [`read_body`] in a layer buffers up to the same limit. A layer that verifies a signature over the body and the
    ///   operation that decodes it agree on one number.
    ///
    /// A layer outside can only lower the limit. It refuses a request early when its `Content-Length` is too large. Its
    /// answer then has its own body. Map that answer to the error schema with [`Server::errors`].
    ///
    /// A body without `Content-Length` that such a layer cuts off fails while the server receives it. The server sees
    /// a broken body and answers `400`, not `413`.
    #[must_use]
    pub fn max_body_bytes(mut self, limit: usize) -> Self {
        self.config.max_body_bytes = limit;
        self
    }

    /// Sets the response for a request that the server answers itself, without the response of your handler.
    ///
    /// The causes are: no route, bad input, missing credentials, the `Err` of a layer, a value that does not fit, the
    /// `Err` of a handler and an encoding failure.
    ///
    /// Default: the `error_response` of the generated `Api`. This method replaces it for this server alone.
    #[must_use]
    pub fn error_response(
        mut self,
        render: impl Fn(Rejection<O::Operation>) -> Response + Send + Sync + 'static,
    ) -> Self {
        self.config.errors = Arc::new(render);
        self
    }

    /// Returns the error responses of the description for a layer outside the server, such as a timeout, a body limit
    /// or an IP flood guard. Such a layer then answers in the same error schema as the operations.
    #[must_use]
    pub fn errors(&self) -> ErrorResponses<O::Operation> {
        ErrorResponses { config: self.config.clone(), schemas: self.ops.errors() }
    }

    /// Returns the server as a tower `Service` over `http` requests. hyper serves it through
    /// `hyper_util::service::TowerToHyperService`.
    pub fn into_service(self) -> ApiService<O, L::Service>
    where
        L: Layer<Endpoint<O>>,
        L::Service: Service<Request, Response = Response> + Clone + Send + 'static,
        <L::Service as Service<Request>>::Error: Into<ApiError>,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        let shared = Arc::new(Shared { ops: self.ops, config: self.config });
        let stack = self.layer.layer(Endpoint { shared: Arc::clone(&shared) });
        ApiService { shared, stack }
    }

    /// Returns an axum `Router` with a route per path template. Merge it next to your own routes or `nest` it under a
    /// prefix. Paths that it does not declare fall through to the fallback of your router.
    #[cfg(feature = "axum")]
    pub fn into_router(self) -> axum::Router
    where
        L: Layer<Endpoint<O>>,
        L::Service: Service<Request, Response = Response> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Error: Into<ApiError>,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        let service = self.into_service();
        service
            .shared
            .ops
            .paths()
            .iter()
            .fold(axum::Router::new(), |router, path| router.route_service(path, service.clone()))
    }
}

/// The error responses that the description declares. They render as the server renders its own.
/// [`Server::errors`] returns this.
///
/// A layer outside the server answers with a status and its own body. Examples are `TimeoutLayer` and
/// `RequestBodyLimitLayer` of tower-http and `tower_governor`. Map such a response through
/// [`ErrorResponses::response`]. Clients then decode it as their typed error.
#[derive(Clone, Debug)]
pub struct ErrorResponses<Id> {
    config: Config<Id>,
    schemas: ProblemSchemas,
}

impl<Id: crate::Operation> ErrorResponses<Id> {
    /// Returns the response for `status` in the error schema of the description for a request that no operation
    /// matched. That is its `default` or `4XX` response. Otherwise it is RFC 9457 `problem+json`. It goes through your
    /// `error_response` option.
    #[must_use]
    pub fn response(&self, status: http::StatusCode, detail: impl Into<String>) -> Response {
        self.config.reject(self.schemas, None, Reason::Denied(ApiError::new(status, detail)), http::HeaderMap::new())
    }
}

/// The operation at the end of your layers.
///
/// It buffers the body, decodes it into its types, runs your handler and encodes its response. It gets the [`Passed`]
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

impl<O: Operations> Service<Request> for Endpoint<O> {
    type Response = Response;
    type Error = ApiError;
    type Future = BoxFuture<'static, Result<Response, ApiError>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> Poll<Result<(), ApiError>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut req: Request) -> Self::Future {
        let shared = Arc::clone(&self.shared);
        let extensions = req.extensions_mut();
        let routed =
            extensions.get::<O::Operation>().copied().zip(extensions.get::<RequestEvent<O::Operation>>().cloned());
        let matched = extensions.remove::<MatchedOperation>();
        let security = extensions.remove::<Passed<O::Value>>();
        let (satisfied, uri, spans) = match matched {
            Some(m) => (m.satisfied, m.uri, m.spans),
            None => (SatisfiedSecurity::default(), req.uri().clone(), Spans::default()),
        };
        Box::pin(async move {
            let Some((operation, event)) = routed else {
                return Err(ApiError::new(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    "a request that the server did not route",
                ));
            };
            let call = Call { config: &shared.config, operation, satisfied, security, event: &event, uri, spans };
            // A handler that panics answers 500 in the error schema: the panic is in the event, not in the body.
            unwound(shared.ops.call(req, call)).await.map_err(|message| {
                event.panicked(message);
                ApiError::new(http::StatusCode::INTERNAL_SERVER_ERROR, "the operation panicked")
            })
        })
    }
}

/// Returns the output of `fut`, or the message of its panic.
async fn unwound<F: Future>(fut: F) -> Result<F::Output, String> {
    let mut fut = std::pin::pin!(fut);
    std::future::poll_fn(move |cx| {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fut.as_mut().poll(cx))) {
            Ok(Poll::Ready(out)) => Poll::Ready(Ok(out)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(payload) => Poll::Ready(Err(payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic without a message".to_owned()))),
        }
    })
    .await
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
    S: Service<Request, Response = Response> + Clone + Send + 'static,
    S::Error: Into<ApiError>,
    S::Future: Send + 'static,
{
    /// Serves a request in the types of Honig without a framework. A generated client also sends to the
    /// service itself: `Client::new(server.into_service())` runs both in memory.
    pub fn handle(&self, req: Request) -> BoxFuture<'static, Response> {
        let (head, body) = req.into_parts();
        Box::pin(respond(Arc::clone(&self.shared), self.stack.clone(), head, body))
    }
}

impl<O, S, B> Service<http::Request<B>> for ApiService<O, S>
where
    O: Operations,
    S: Service<Request, Response = Response> + Clone + Send + 'static,
    S::Error: Into<ApiError>,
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
        let (shared, stack) = (Arc::clone(&self.shared), self.stack.clone());
        Box::pin(async move {
            let (head, body) = req.into_parts();
            // Over HTTP/1 a body past the limit is read on for a while, so the client reads the 413 and not a broken
            // pipe.
            let http1 = head.version < http::Version::HTTP_2;
            // A request without a body (a `GET`) gets no slot for one.
            let body = if http_body::Body::is_end_stream(&body) {
                Body::default()
            } else {
                Body::stream(unread(body, &head.headers, shared.config.max_body_bytes, http1))
            };
            let mut resp = respond(shared, stack, head, body).await;
            if http1 && resp.status() == http::StatusCode::PAYLOAD_TOO_LARGE {
                resp.headers_mut().insert(http::header::CONNECTION, http::HeaderValue::from_static("close"));
            }
            Ok(resp)
        })
    }
}

/// Returns route, check credentials and run the layers and the operation, with the wide event in the extensions.
async fn respond<O, S>(shared: Arc<Shared<O>>, mut stack: S, head: http::request::Parts, body: Body) -> Response
where
    O: Operations,
    S: Service<Request, Response = Response>,
    S::Error: Into<ApiError>,
{
    let started = std::time::Instant::now();
    let config = &shared.config;
    let (operation, spans, op, satisfied, method) = {
        let target = head.uri.path_and_query().map_or("/", http::uri::PathAndQuery::as_str);
        let (operation, spans) = match shared.ops.route(head.method.as_str(), target) {
            Ok(routed) => routed,
            Err(rejection) => return config.unrouted(shared.ops.errors(), &head, rejection),
        };
        let op = crate::Operation::op(operation);
        let method = head.method.clone();
        let raw_query = head.uri.query().unwrap_or_default();
        let satisfied =
            crate::server::auth::check_auth(&head.headers, &crate::params::parse_query(raw_query), op.security);
        match satisfied {
            Some(satisfied) => (operation, spans, op, satisfied, method),
            None => return refused(config, operation, &method, Reason::Unauthorized, head.headers.clone(), started),
        }
    };
    // The head moves into the layers. A refusal renders by `Accept` alone (a shared buffer and not a copy).
    let accept = head.headers.get(http::header::ACCEPT).cloned();
    let uri = head.uri.clone();
    let conditions = Conditions::of(&head);
    let ranges = Ranges::of(&head, op.ranges);
    let remote = Remote::of(&head.headers);
    let mut req = Request::from_parts(head, body);
    let (passed, alternative) = match authorize(&shared.ops, &req, op.security, &satisfied.auth).await {
        Ok(passed) => passed,
        Err(reason) => return refused(config, operation, &method, reason, req.headers().clone(), started),
    };
    let mut satisfied = satisfied;
    satisfied.keep(alternative);
    let event = RequestEvent::new(Some(operation), method.clone());
    event.security(&satisfied);
    let extensions = req.extensions_mut();
    extensions.remove::<Passed<O::Value>>();
    if let Some(passed) = passed {
        extensions.insert(passed);
    }
    extensions.insert(operation);
    extensions.insert(event.clone());
    extensions.insert(MatchedOperation { satisfied, body_limit: config.max_body_bytes, uri, spans });
    let through = async {
        std::future::poll_fn(|cx| stack.poll_ready(cx)).await.map_err(Into::into)?;
        stack.call(req).await.map_err(Into::into)
    };
    let mut resp = match traced(op, remote, through).await {
        Ok(resp) => ranges.answer(conditions.answer(resp)),
        Err(e) => {
            let reason = Reason::Denied(e);
            event.fail(&reason);
            let mut headers = http::HeaderMap::new();
            if let Some(accept) = accept {
                headers.insert(http::header::ACCEPT, accept);
            }
            config.reject(op.errors, Some(operation), reason, headers)
        }
    };
    // Every 401 carries a challenge (RFC 9110 section 15.5.2): a refusal of the server, of a layer or of a handler.
    challenge(&mut resp, op.security);
    event.finish(for_method(&method, resp), started)
}

/// Returns the answer to a request that its credentials did not let through, with its event in the extensions.
fn refused<Id: crate::Operation>(
    config: &Config<Id>,
    operation: Id,
    method: &http::Method,
    reason: Reason,
    headers: http::HeaderMap,
    started: std::time::Instant,
) -> Response {
    let op = operation.op();
    let event = RequestEvent::new(Some(operation), method.clone());
    event.fail(&reason);
    let mut resp = config.reject(op.errors, Some(operation), reason, headers);
    challenge(&mut resp, op.security);
    event.finish(for_method(method, resp), started)
}

/// Returns who sent the request: the first alternative of `requirements` whose every scheme the `Api` accepts and whose
/// scopes its credentials grant, with the value of each of its schemes. `None` when no alternative passes but an empty
/// one (`{}`) lets an anonymous request in. A credential that the `Api` refuses never falls back to anonymous.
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
) -> Result<(Option<Passed<O::Value>>, &'r [Requirement]), Reason> {
    if requirements.is_empty() {
        return Ok((None, &[]));
    }
    let mut verified: Vec<(&'static str, Option<Verified<O::Value>>)> = Vec::new();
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
                    let verdict = ops.verify(name, credential, req).await.map_err(Reason::Denied)?;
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
        return Ok((Some(Passed { alternative, values }), alt));
    }
    if let Some((scheme, required, missing)) = lacking {
        return Err(Reason::Denied(insufficient_scope(scheme, required, &missing)));
    }
    if !refused && requirements.iter().any(|alt| alt.is_empty()) {
        return Ok((None, &[]));
    }
    Err(Reason::Unauthorized)
}

/// Returns the `403` of credentials of `scheme` that lack the scopes `missing` of the `required` ones. For a bearer
/// token its challenge names the scopes that the token needs (RFC 6750 section 3), unless one is no valid header
/// text. Other schemes have no such challenge.
fn insufficient_scope(scheme: Scheme, required: &[&str], missing: &[&str]) -> ApiError {
    let names: Vec<String> = missing.iter().map(|s| format!("`{s}`")).collect();
    let message = format!("the credentials lack some required scopes: {}", names.join(", "));
    let error = ApiError::new(http::StatusCode::FORBIDDEN, message);
    if !matches!(scheme, Scheme::Bearer(_)) {
        return error;
    }
    let challenge = format!("Bearer error=\"insufficient_scope\", scope=\"{}\"", required.join(" "));
    let challenge = http::HeaderValue::from_str(&challenge)
        .unwrap_or_else(|_| http::HeaderValue::from_static("Bearer error=\"insufficient_scope\""));
    error.with_header(http::header::WWW_AUTHENTICATE, challenge)
}

/// Returns one span per request. Its name and attributes follow the HTTP server conventions of OpenTelemetry.
/// `tracing-opentelemetry` exports it as it is. Your layers, your handler and their logs run inside it.
#[cfg(feature = "tracing")]
async fn traced(
    op: &Op,
    remote: Remote,
    run: impl Future<Output = Result<Response, ApiError>>,
) -> Result<Response, ApiError> {
    let span = tracing::info_span!(
        "request",
        "otel.name" = op.span,
        "otel.kind" = "server",
        "http.request.method" = op.method,
        "http.route" = op.route,
        "http.response.status_code" = tracing::field::Empty,
        "otel.status_code" = tracing::field::Empty,
        operation = op.name,
    );
    remote.adopt(&span);
    let resp = tracing::Instrument::instrument(run, span.clone()).await;
    let status = resp.as_ref().map_or_else(|e| e.status, http::Response::status).as_u16();
    span.record("http.response.status_code", status);
    if status >= http::StatusCode::INTERNAL_SERVER_ERROR.as_u16() {
        span.record("otel.status_code", "ERROR");
    }
    resp
}

#[cfg(not(feature = "tracing"))]
async fn traced(
    _: &Op,
    _: Remote,
    run: impl Future<Output = Result<Response, ApiError>>,
) -> Result<Response, ApiError> {
    run.await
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
            Box::new(ApiError::new(http::StatusCode::TOO_MANY_REQUESTS, "slow down"));
        assert_eq!(ApiError::from(own).status, 429, "a later layer's refusal passes through");
        let elapsed: Box<dyn std::error::Error + Send + Sync> = "request timed out".into();
        let e = ApiError::from(elapsed);
        assert_eq!((e.status.as_u16(), e.message.as_str()), (503, "request timed out"));
    }
}
