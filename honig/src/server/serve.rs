//! Serving one operation once your layers let it through. The steps are the body, decoding, your handler
//! and encoding in that order. Generated code gives what differs per operation. That is an [`Op`], a decoder and an
//! encoder.

use bytes::Bytes;
use std::future::Future;
use std::sync::Arc;

use super::event::Event;
#[cfg(any(test, doc))]
use super::operation::Op;
use super::operation::{Operation, ProblemSchemas};
use crate::{
    ApiError, Body, Context, Reason, Rejection, Request, Response, auth::Requirement, auth::Scheme, params::Query,
    reject::BODY_LIMIT, server::auth::SatisfiedSecurity, server::route::Spans,
};

/// What the server does besides routing and your layers: the builder options of [`Server`](crate::Server). `Id` is
/// the generated `Operation` of the API.
pub struct Config<Id> {
    /// The largest request body buffered, in bytes.
    pub(crate) max_body_bytes: usize,
    /// Renders a request the server answers without your handler's response: the `error_response` of the `Api`.
    pub(crate) errors: fn(Rejection<Id>) -> Response,
}

impl<Id> Clone for Config<Id> {
    fn clone(&self) -> Self {
        Self { max_body_bytes: self.max_body_bytes, errors: self.errors }
    }
}

impl<Id: Operation> Default for Config<Id> {
    fn default() -> Self {
        Self { max_body_bytes: BODY_LIMIT, errors: |rejection| rejection.response() }
    }
}

impl<Id> std::fmt::Debug for Config<Id> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("max_body_bytes", &self.max_body_bytes).finish_non_exhaustive()
    }
}

impl<Id: Operation> Config<Id> {
    /// Returns the response to `reason` through the error renderer.
    pub(crate) fn reject(
        &self,
        errors: ProblemSchemas,
        operation: Option<Id>,
        reason: Reason,
        accept: Option<http::HeaderValue>,
    ) -> Response {
        let status = reason.status().as_u16();
        let schema = errors(operation.map(Operation::name), status);
        let media = operation.map_or(&[][..], |o| (o.op().error_media)(status));
        (self.errors)(Rejection { reason, operation, schema, media, accept })
    }

    /// Returns the response to a request that no operation matches (404 or 405) in a span of its own. An `OPTIONS`
    /// of a path that declares no `options` gets `204` with the methods of the path in `Allow` (RFC 9110 section
    /// 9.3.7).
    pub(crate) fn unrouted(&self, errors: ProblemSchemas, head: &http::request::Parts, reason: Reason) -> Response {
        let event = Event::new(None, &head.method);
        if let (true, Reason::MethodNotAllowed(allow)) = (head.method == http::Method::OPTIONS, &reason) {
            let mut resp = crate::message::new_response(http::StatusCode::NO_CONTENT.as_u16());
            if let Ok(value) = http::HeaderValue::from_str(&crate::reject::allow_header(allow)) {
                resp.headers_mut().insert(http::header::ALLOW, value);
            }
            return event.finish(resp);
        }
        event.fail(&reason);
        let resp = event.span().in_scope(|| self.reject(errors, None, reason, accept_of(&head.headers)));
        event.finish(for_method(&head.method, resp))
    }
}

/// A routed request.
#[derive(Debug)]
pub struct Routed<'r> {
    /// The request; an operation that consumes its body moves it out.
    pub request: &'r mut Request,
    /// The path template's variables, in order.
    pub caps: &'r [&'r str],
    /// The query string without `?`.
    pub raw_query: &'r str,
}

/// What an operation's parameter decoder decodes.
#[derive(Debug)]
pub struct Incoming<'r> {
    /// The request; its body is empty when the operation consumes it.
    pub request: &'r Request,
    /// The path template's variables, in order.
    pub caps: &'r [&'r str],
    /// The query string without `?`.
    pub raw_query: &'r str,
    /// The query string's pairs, decoded.
    pub query: &'r Query<'r>,
    /// The body. It is moved out of the request when the operation consumes it. Otherwise it shares the request's.
    pub body: Bytes,
    /// The body still to come when the operation consumes it as it arrives. Otherwise empty.
    pub stream: crate::ByteStream,
    /// The index in [`Op::produces`] of the media type `Accept` chose: what the handler answers in.
    pub media: usize,
}

/// What the server found out about a request before your layers, in its extensions: the credentials that
/// [`Secured`](super::service::Secured) gives, the body limit of [`read_body`](super::service::read_body) and where
/// the path variables are. A layer identifies the operation by the generated `Operation` enum, also a layer for any
/// API through the [`Operation`] trait. A name as text would invite a `match` that is not exhaustive:
///
/// ```compile_fail
/// let name = honig::MatchedOperation::name;
/// ```
#[derive(Debug, Clone)]
pub(crate) struct MatchedOperation {
    pub(crate) satisfied: SatisfiedSecurity,
    pub(crate) body_limit: usize,
    /// The target that was routed and where its path variables are: the operation reads them as routed.
    pub(crate) uri: http::Uri,
    pub(crate) spans: Spans,
    /// The wide event of the request, which the operation records into.
    pub(crate) event: Event,
}

/// What your layers found out about a request on its way to the operation. Generated code passes it through.
#[derive(Debug)]
pub struct Call<C, Id> {
    pub(crate) config: Arc<Config<Id>>,
    pub(crate) operation: Id,
    pub(crate) security: C,
    pub(crate) event: Event,
    pub(crate) matched: MatchedOperation,
}

impl<C, Id> Call<C, Id> {
    /// Returns the call with `f` of what the server verified: the generated code makes the `Security` of the operation
    /// of it, or `()` for an operation without `security`.
    pub fn map<D>(self, f: impl FnOnce(C) -> D) -> Call<D, Id> {
        let Self { config, operation, security, event, matched } = self;
        Call { config, operation, security: f(security), event, matched }
    }
}

impl<C, Id: Copy> Call<C, Id> {
    /// Returns the operation that the server routed the request to.
    pub const fn operation(&self) -> Id {
        self.operation
    }

    /// Returns the target that the server routed: its path variables are in it, wherever a layer took the request.
    #[must_use]
    pub const fn uri(&self) -> &http::Uri {
        &self.matched.uri
    }

    /// Returns the path variables in `path`, the routed path as [`normalize_path`](crate::server::route::normalize_path) gives it.
    #[must_use]
    pub fn captures<'p>(&self, path: &'p str) -> crate::server::route::Captures<'p> {
        self.matched.spans.captures(path)
    }
}

/// Returns the `Accept` header as text.
fn accept_text(headers: &http::HeaderMap) -> Option<std::borrow::Cow<'_, str>> {
    crate::message::first_header(headers, http::header::ACCEPT)
}

/// The `Accept` of a request: all that the error renderer gets of its headers.
pub(crate) fn accept_of(headers: &http::HeaderMap) -> Option<http::HeaderValue> {
    headers.get(http::header::ACCEPT).cloned()
}

/// Returns the response as `method` gets it. A `HEAD` gets the headers of the `GET` without its body (RFC 9110 section
/// 9.3.2). A body in memory keeps its length as `Content-Length`. A streamed one is never consumed.
pub(crate) fn for_method(method: &http::Method, resp: Response) -> Response {
    if method != http::Method::HEAD {
        return resp;
    }
    let (mut head, body) = resp.into_parts();
    if !body.is_streamed() && !head.headers.contains_key(http::header::CONTENT_LENGTH) {
        head.headers.insert(http::header::CONTENT_LENGTH, http::HeaderValue::from(body.len()));
    }
    Response::from_parts(head, Body::default())
}

/// The future of an operation's own steps.
pub type StepFuture<'r> = std::pin::Pin<Box<dyn Future<Output = Result<Response, Reason>> + Send + 'r>>;

/// The steps that differ per operation besides its [`Op`].
///
/// They parse the parameters, run your handler and write its response.
/// [`Steps`] implements it for each operation. Behind a trait object [`serve`] is compiled once for your server and
/// not once per operation.
pub trait OpSteps<C, Id>: Sync {
    /// Returns the steps for one request from where it was routed, who sent it and its context, which the handler
    /// receives.
    fn run<'r>(&'r self, place: Place<'r>, security: C, ctx: Context<Id>) -> StepFuture<'r>;
}

/// Where a request was routed and the body that the operation consumes: [`Incoming`] without the request, which
/// moves into the handler with its [`Context`].
#[derive(Debug)]
pub struct Place<'r> {
    caps: &'r [&'r str],
    raw_query: &'r str,
    query: &'r Query<'r>,
    taken: Option<Body>,
    media: usize,
}

impl<'r> Place<'r> {
    /// Returns what the parameters decode from: the request of `ctx` and this place.
    fn incoming<Id>(self, ctx: &'r Context<Id>) -> Incoming<'r> {
        let request = &ctx.request;
        let (body, stream) = match self.taken {
            Some(taken) => taken.into_parts(),
            None => (request.body().shared(), crate::ByteStream::default()),
        };
        Incoming {
            request,
            caps: self.caps,
            raw_query: self.raw_query,
            query: self.query,
            body,
            stream,
            media: self.media,
        }
    }
}

/// What a handler receives: the decoded parameters, who sent the request and the rest of the request.
#[derive(Debug)]
#[non_exhaustive]
pub struct HandlerRequest<P, S, Id> {
    /// The parameters and the body, decoded and checked.
    pub params: P,
    /// What your `verify_` methods returned for the sender: `()` for an operation without `security`.
    pub security: S,
    /// The method, the headers and the rest of the request.
    pub ctx: Context<Id>,
}

/// What the future of a handler resolves to in a box. [`Steps::call`] returns it.
pub type HandlerFuture<'r, R> = std::pin::Pin<Box<dyn Future<Output = Result<R, ApiError>> + Send + 'r>>;

/// The steps of one operation from its own functions. Generated code fills one per operation.
pub struct Steps<'a, A, C, P, R, Id> {
    /// Your server.
    pub api: &'a A,
    /// Reads the parameters.
    pub decode: for<'r> fn(Incoming<'r>) -> Result<P, Reason>,
    /// Runs your handler with who sent the request: the generated `Security` of the operation, or `()` for an
    /// operation without `security`.
    pub call: for<'r> fn(&'r A, HandlerRequest<P, C, Id>) -> HandlerFuture<'r, R>,
    /// Writes its response in the media type that `Accept` chose (an index in [`Op::produces`]).
    pub encode: fn(R, usize) -> Result<Response, crate::ClientError>,
}

impl<A, C, P, R, Id> std::fmt::Debug for Steps<'_, A, C, P, R, Id> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Steps").finish_non_exhaustive()
    }
}

impl<A: Sync, C: Send + 'static, P: Send, R, Id: Send + Sync> OpSteps<C, Id> for Steps<'_, A, C, P, R, Id> {
    fn run<'r>(&'r self, place: Place<'r>, security: C, ctx: Context<Id>) -> StepFuture<'r> {
        Box::pin(async move {
            let media = place.media;
            // Decoding checks every keyword of the description: the handler gets only valid parameters.
            let params = (self.decode)(place.incoming(&ctx))?;
            let response =
                (self.call)(self.api, HandlerRequest { params, security, ctx }).await.map_err(Reason::Handler)?;
            (self.encode)(response, media).map_err(|e| Reason::Encode(e.to_string()))
        })
    }
}

/// Serves `routed` as the operation of `call` for who your layers found.
///
/// Read the body, decode it into its types, run your handler and encode its response. Every failure goes through
/// the error renderer.
pub async fn serve<C, Id: Operation>(routed: Routed<'_>, call: Call<C, Id>, steps: &dyn OpSteps<C, Id>) -> Response {
    let Routed { request, caps, raw_query } = routed;
    let Call { config, operation, security, event, matched } = call;
    let op = operation.op();
    let fail = |accept: Option<http::HeaderValue>, reason: Reason| {
        event.fail(&reason);
        config.reject(op.errors, Some(operation), reason, accept)
    };
    let query = match crate::params::parse_query_strict(raw_query) {
        Ok(query) => query,
        Err(reason) => return fail(accept_of(request.headers()), reason),
    };
    // 406 before the body is consumed: no answer the client accepts is worth receiving it for.
    let media = if op.produces.is_empty() {
        0
    } else {
        match crate::media::negotiate(accept_text(request.headers()).as_deref(), op.produces) {
            Some(i) => i,
            None => {
                return fail(accept_of(request.headers()), Reason::NotAcceptable(op.produces.to_vec()));
            }
        }
    };
    // 413 before the body is decoded: a declared length past the limit would only arrive to be refused. A client that
    // waits with `Expect: 100-continue` sends nothing; one that sends anyway is read on, so it reads the 413.
    let declared =
        request.headers().get(http::header::CONTENT_LENGTH).and_then(|n| n.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|n| n > config.max_body_bytes) {
        if !request.headers().contains_key(http::header::EXPECT) {
            drop(request.body_mut().buffer(0).await);
        }
        return fail(accept_of(request.headers()), Reason::PayloadTooLarge(config.max_body_bytes));
    }
    // Every body but a binary or sequential one is buffered whole here once your layers let the request through.
    if !op.takes_body
        && let Err(e) = request.body_mut().buffer(config.max_body_bytes).await
    {
        return fail(accept_of(request.headers()), Reason::unread_body(e, config.max_body_bytes));
    }
    // Before the body may move into the parameters; a streamed one counts as 0.
    event.received(request.body().len());
    let taken = op.takes_body.then(|| std::mem::take(request.body_mut()));
    let accept = accept_of(request.headers());
    let ctx = Context::new(std::mem::take(request), operation, matched.satisfied);
    let place = Place { caps, raw_query, query: &query, taken, media };
    match steps.run(place, security, ctx).await {
        Ok(resp) => resp,
        Err(reason) => fail(accept, reason),
    }
}

/// Serves `routed` as the operation of `call` for who your layers found. Its `security` requires credentials. Without
/// them the answer is 401.
pub async fn serve_signed_in<C, Id: Operation>(
    routed: Routed<'_>,
    call: Call<Option<C>, Id>,
    steps: &dyn OpSteps<C, Id>,
) -> Response {
    let Call { config, operation, security, event, matched } = call;
    let Some(security) = security else {
        event.fail(&Reason::Unauthorized);
        let errors = operation.op().errors;
        return config.reject(errors, Some(operation), Reason::Unauthorized, accept_of(routed.request.headers()));
    };
    serve(routed, Call { config, operation, security, event, matched }, steps).await
}

/// Adds the `WWW-Authenticate` challenge of a 401 (RFC 9110 section 11.6.1). There is one per HTTP scheme that
/// `security` accepts. The error renderer may set its own.
pub(crate) fn challenge(resp: &mut Response, security: &[&[Requirement]]) {
    if resp.status() != http::StatusCode::UNAUTHORIZED || resp.headers().contains_key(http::header::WWW_AUTHENTICATE) {
        return;
    }
    let mut seen: Vec<&str> = Vec::new();
    for (scheme, _) in security.iter().flat_map(|alt| alt.iter()) {
        let token = match scheme {
            #[cfg(feature = "base64")]
            Scheme::Basic(_) => "Basic",
            Scheme::Bearer(_) => "Bearer",
            Scheme::Http(_, token) => token,
            Scheme::ApiKey(..) | Scheme::MutualTls(_) => continue,
        };
        if !seen.contains(&token) {
            seen.push(token);
            if let Ok(token) = http::HeaderValue::from_str(token) {
                resp.headers_mut().append(http::header::WWW_AUTHENTICATE, token);
            }
        }
    }
}

/// One operation for the tests of Honig.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TestOp;

#[cfg(test)]
impl crate::sealed::Sealed for TestOp {}

#[cfg(test)]
impl Operation for TestOp {
    fn op(self) -> &'static Op {
        static OP: Op = Op {
            name: "update_product",
            method: "PUT",
            route: "/products/{id}",
            span: "PUT /products/{id}",
            security: &[],
            takes_body: false,
            errors: |_, _| None,
            error_media: |_| &[],
            produces: &[],
            ranges: false,
        };
        &OP
    }
}
