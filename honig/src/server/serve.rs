//! Serving one operation once your layers let it through, as a machine of states: [`Arrived`], [`Collected`],
//! [`Decoded`] and [`Handled`]. Generated code gives what differs per operation. That is an [`OperationSpec`], a decoder and an
//! encoder.

use bytes::Bytes;
use std::future::Future;
use std::sync::Arc;

use super::event::Event;
use super::operation::{Operation, OperationSpec};
use crate::{
    ApiError, Body, Context, RejectedRequest, Rejection, Request, Response, auth::Requirement, auth::Scheme,
    params::Query, reject::BODY_LIMIT, server::auth::PresentedCredentials, server::route::Spans,
};

/// What the server does besides routing and your layers: the builder options of [`Server`](crate::Server). `Id` is
/// the generated `Operation` of the API.
pub struct Config<Id> {
    /// The largest request body buffered, in bytes.
    pub(crate) max_body_bytes: usize,
    /// The largest request body of an operation, in bytes, in place of `max_body_bytes`.
    pub(crate) body_limits: Vec<(Id, usize)>,
    /// The time one pattern match may take while the server handles a request.
    #[cfg(feature = "pattern")]
    pub(crate) max_pattern_time: Option<std::time::Duration>,
    /// When a WebSocket pings a quiet client.
    #[cfg(feature = "websocket")]
    pub(crate) keepalive: crate::websocket::Keepalive,
    /// Renders a request the server answers without your handler's response: the `error_response` of the `Api`.
    pub(crate) errors: fn(RejectedRequest<Id>) -> Response,
}

impl<Id: Clone> Clone for Config<Id> {
    fn clone(&self) -> Self {
        Self {
            max_body_bytes: self.max_body_bytes,
            body_limits: self.body_limits.clone(),
            #[cfg(feature = "pattern")]
            max_pattern_time: self.max_pattern_time,
            #[cfg(feature = "websocket")]
            keepalive: self.keepalive,
            errors: self.errors,
        }
    }
}

impl<Id: Operation> Default for Config<Id> {
    fn default() -> Self {
        Self {
            max_body_bytes: BODY_LIMIT,
            body_limits: Vec::new(),
            #[cfg(feature = "pattern")]
            max_pattern_time: None,
            #[cfg(feature = "websocket")]
            keepalive: crate::websocket::Keepalive::default(),
            errors: |rejection| rejection.response(),
        }
    }
}

impl<Id> std::fmt::Debug for Config<Id> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("max_body_bytes", &self.max_body_bytes).finish_non_exhaustive()
    }
}

impl<Id: Operation> Config<Id> {
    /// Returns the largest request body of `operation` in bytes.
    pub(crate) fn body_limit(&self, operation: Id) -> usize {
        self.body_limits.iter().find(|(id, _)| *id == operation).map_or(self.max_body_bytes, |(_, limit)| *limit)
    }

    /// Returns the response to `rejection` through the error renderer.
    pub(crate) fn reject(
        &self,
        operation: Option<Id>,
        rejection: Rejection,
        accept: Option<http::HeaderValue>,
    ) -> Response {
        (self.errors)(rejected_request(operation, rejection, accept))
    }

    /// Returns the response to a request that no operation matches (400, 404, 405 or 501) in a span of its own. An
    /// `OPTIONS` of a path that declares no `options` gets `204` with the methods of the path in `Allow`, and one of
    /// the whole server (`*`) gets `204` (RFC 9110 section 9.3.7).
    pub(crate) fn unrouted(&self, head: &http::request::Parts, rejection: Rejection) -> Response {
        let event = Event::new(None, &head.method);
        if head.method == http::Method::OPTIONS {
            let allow = if let Rejection::MethodNotAllowed(allow) = &rejection {
                Some(Some(crate::reject::allow_header(allow)))
            } else if matches!(rejection, Rejection::InvalidTarget) && head.uri.path() == "*" {
                Some(None)
            } else {
                None
            };
            if let Some(allow) = allow {
                let mut resp = crate::message::new_response(http::StatusCode::NO_CONTENT);
                if let Some(value) = allow.and_then(|a| http::HeaderValue::from_str(&a).ok()) {
                    resp.headers_mut().insert(http::header::ALLOW, value);
                }
                return event.finish(resp);
            }
        }
        event.fail(&rejection);
        let resp = event.span().in_scope(|| self.reject(None, rejection, accept_of(&head.headers)));
        event.finish(for_method(&head.method, None, resp))
    }
}

/// Returns the rejected request of `rejection` with the error media types of `operation` for its status.
fn rejected_request<Id: Operation>(
    operation: Option<Id>,
    rejection: Rejection,
    accept: Option<http::HeaderValue>,
) -> RejectedRequest<Id> {
    let media_types = operation.map_or(&[][..], |o| (o.op().error_media)(rejection.status()));
    RejectedRequest { rejection, operation, media_types, accept }
}

/// A routed request.
#[derive(Debug)]
pub struct Routed<'r> {
    /// The request; an operation that consumes its body moves it out.
    pub request: &'r mut Request,
    /// The path template's variables, in order.
    pub captures: &'r [&'r str],
    /// The query string without `?`.
    pub raw_query: &'r str,
}

/// What an operation's parameter decoder decodes.
#[derive(Debug)]
pub struct DecoderInput<'r> {
    /// The request; its body is empty when the operation consumes it.
    pub request: &'r Request,
    /// The path template's variables, in order.
    pub captures: &'r [&'r str],
    /// The query string without `?`.
    pub raw_query: &'r str,
    /// The query string's pairs, decoded.
    pub query: &'r Query<'r>,
    /// The body. It is moved out of the request when the operation consumes it. Otherwise it shares the request's.
    pub body: Bytes,
    /// The body still to come when the operation consumes it as it arrives. Otherwise empty.
    pub stream: crate::ByteStream,
    /// The index in [`OperationSpec::produces`] of the media type `Accept` chose: what the handler answers in.
    pub media: usize,
}

/// What the server found out about a request before your layers, in its extensions: the credentials that
/// [`Presents`](super::service::Presents) gives, the body limit of [`read_body`](super::service::read_body) and where
/// the path variables are. A layer identifies the operation by the generated `Operation` enum, also a layer for any
/// API through the [`Operation`] trait. A name as text would invite a `match` that is not exhaustive:
///
/// ```compile_fail
/// let name = honig::MatchedOperation::name;
/// ```
#[derive(Debug, Clone)]
pub(crate) struct MatchedOperation {
    pub(crate) satisfied: PresentedCredentials,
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
    /// Returns what the server verified, and the call without it.
    #[doc(hidden)]
    pub fn split(self) -> (C, Call<(), Id>) {
        let Self { config, operation, security, event, matched } = self;
        (security, Call { config, operation, security: (), event, matched })
    }

    /// Returns the call with `f` of what the server verified: the generated code makes the `Security` of the operation
    /// of it, or `()` for an operation without `security`.
    pub fn map<D>(self, f: impl FnOnce(C) -> D) -> Call<D, Id> {
        let Self { config, operation, security, event, matched } = self;
        Call { config, operation, security: f(security), event, matched }
    }
}

impl<C, Id> Call<C, Id> {
    /// Returns the error renderer of the server: what answers the rejected request of a step of [`Arrived`].
    #[must_use]
    pub fn error_renderer(&self) -> fn(RejectedRequest<Id>) -> Response {
        self.config.errors
    }
}

impl<C, Id: Operation> Call<C, Id> {
    /// Returns the answer to `request` that its operation refuses itself: `rejection`, as the error renderer of the
    /// server gives it.
    /// Returns the path variables of the routed request, percent-decoded, in the order of its template.
    ///
    /// # Errors
    /// [`Rejection::Decode`] for a variable that is not UTF-8 once percent-decoded.
    #[doc(hidden)]
    pub fn path_values(&self) -> Result<Vec<String>, Rejection> {
        let path = crate::server::route::normalize_path(self.uri().path());
        let decode = |capture: &&str| {
            crate::params::pct_decode(capture)
                .ok_or_else(|| Rejection::Decode(format!("the path variable `{capture}` is not percent-encoded UTF-8")))
        };
        self.captures(&path).iter().map(decode).collect()
    }

    /// Returns the most bytes that one message of a WebSocket of the operation may have: its body limit.
    #[doc(hidden)]
    #[must_use]
    pub fn max_message(&self) -> usize {
        self.config.body_limit(self.operation)
    }

    /// Returns when a WebSocket of the operation pings a quiet client.
    #[cfg(feature = "websocket")]
    #[doc(hidden)]
    #[must_use]
    pub fn keepalive(&self) -> crate::websocket::Keepalive {
        self.config.keepalive
    }

    #[doc(hidden)]
    #[must_use]
    pub fn refuse(&self, request: &Request, rejection: Rejection) -> Response {
        self.config.reject(Some(self.operation), rejection, accept_of(request.headers()))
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

    /// Serves `request` with `operation`, the generated function of the operation that the server routed it to.
    ///
    /// `operation` gets the `Api` that `api` finds in `routes`. The error renderer answers a request that it rejects.
    #[expect(
        clippy::manual_async_fn,
        reason = "a block and not an `async fn`: the arguments are not copied into the future a second time"
    )]
    pub fn serve<R, A: ?Sized>(
        self,
        routes: Arc<R>,
        api: impl Fn(&R) -> &A,
        mut request: Request,
        operation: impl AsyncFnOnce(&A, Routed<'_>, Self) -> Result<Response, Box<RejectedRequest<Id>>>,
    ) -> impl Future<Output = Response> {
        async move {
            let uri = self.uri().clone();
            let (path, raw_query) = crate::message::split_uri(&uri);
            let path = crate::server::route::normalize_path(path);
            let captures = self.captures(&path);
            let error_renderer = self.error_renderer();
            let routed = Routed { request: &mut request, captures: &captures, raw_query };
            operation(api(&routes), routed, self).await.unwrap_or_else(|rejection| error_renderer(*rejection))
        }
    }
}

/// Refuses a body whose `Content-Encoding` is other than `identity`.
///
/// The server inflates no coding, so a body that no layer outside it inflated would decode as its compressed bytes.
///
/// # Errors
/// [`Rejection::UnsupportedEncoding`] with the coding sent.
fn check_encoding(headers: &http::HeaderMap) -> Result<(), Rejection> {
    for value in headers.get_all(http::header::CONTENT_ENCODING) {
        let text = String::from_utf8_lossy(value.as_bytes());
        let coding = text.split(',').map(str::trim).find(|c| !c.is_empty() && !c.eq_ignore_ascii_case("identity"));
        if let Some(coding) = coding {
            return Err(Rejection::UnsupportedEncoding(coding.to_owned()));
        }
    }
    Ok(())
}

/// The `Accept` of a request: all that the error renderer gets of its headers.
pub(crate) fn accept_of(headers: &http::HeaderMap) -> Option<http::HeaderValue> {
    headers.get(http::header::ACCEPT).cloned()
}

/// Returns the response as `method` gets it from `operation`. A `HEAD` gets the headers of the `GET` without its body
/// (RFC 9110 section 9.3.2). A body in memory keeps its length as `Content-Length`. A streamed one is never consumed.
/// The body of a declared `HEAD` operation says nothing of the `GET`, so its length is not sent.
pub(crate) fn for_method(method: &http::Method, operation: Option<&OperationSpec>, resp: Response) -> Response {
    if method != http::Method::HEAD {
        return resp;
    }
    let (mut head, body) = resp.into_parts();
    let declared = operation.is_some_and(|op| op.method == http::Method::HEAD);
    if !declared && !body.is_streamed() && !head.headers.contains_key(http::header::CONTENT_LENGTH) {
        head.headers.insert(http::header::CONTENT_LENGTH, http::HeaderValue::from(body.len()));
    }
    Response::from_parts(head, Body::default())
}

/// What a step that fails reports: the rejected request for the error renderer, with the `Accept` of the request.
#[derive(Debug)]
struct Exit<Id> {
    operation: Id,
    event: Event,
    accept: Option<http::HeaderValue>,
}

impl<Id: Operation> Exit<Id> {
    /// Returns the rejected request of `rejection` and records it in the event of the request.
    fn fail(&self, rejection: Rejection) -> Box<RejectedRequest<Id>> {
        self.event.fail(&rejection);
        Box::new(rejected_request(Some(self.operation), rejection, self.accept.clone()))
    }
}

/// A request routed to its operation: the first state of serving it. `C` is what the server verified of who sent it.
///
/// Each state has one step to the next. A step that fails returns the [`RejectedRequest`] instead, which
/// [`Call::error_renderer`] answers:
///
/// 1. [`Arrived::signed_in`]: `401` without credentials, for an operation with `security`. [`Arrived::anonymous`]
///    for one without.
/// 2. [`Arrived::read_body`]: the query, `406`, `413` and the body.
/// 3. [`Collected::decode`]: the parameters and the body, checked.
/// 4. [`Decoded::call`]: your handler.
/// 5. [`Handled::encode`]: its response.
///
/// A step exists only on its own state, so the steps cannot run out of order:
///
/// ```compile_fail
/// # use honig::__private::Arrived;
/// # fn skip<Id: honig::Operation>(arrived: Arrived<'_, (), Id>) {
/// arrived.decode::<()>();
/// # }
/// ```
#[derive(Debug)]
pub struct Arrived<'r, C, Id> {
    routed: Routed<'r>,
    security: C,
    exit: Exit<Id>,
    matched: MatchedOperation,
}

impl<'r, C, Id: Operation> Arrived<'r, C, Id> {
    /// Starts serving `routed` as the operation of `call`.
    pub fn new(routed: Routed<'r>, call: Call<C, Id>) -> Self {
        let Call { operation, security, event, matched, .. } = call;
        let accept = accept_of(routed.request.headers());
        Self { routed, security, exit: Exit { operation, event, accept }, matched }
    }

    /// Returns the request with its query parsed and its body read: `406` when no media type of the operation fits
    /// `Accept`, `413` past the body limit.
    ///
    /// # Errors
    /// The rejected request, which the error renderer of the server answers.
    #[expect(
        clippy::manual_async_fn,
        reason = "a block and not an `async fn`: the arguments are not copied into the future a second time"
    )]
    pub fn read_body(self) -> impl Future<Output = Result<Collected<'r, C, Id>, Box<RejectedRequest<Id>>>> {
        async move {
            let Routed { request, captures, raw_query } = self.routed;
            let op = self.exit.operation.op();
            let query = crate::params::parse_query_strict(raw_query).map_err(|rejection| self.exit.fail(rejection))?;
            // 406 before the body is consumed: no answer the client accepts is worth receiving it for.
            let media = if op.produces.is_empty() {
                0
            } else {
                // The `Accept` that `Arrived::new` took from this request.
                let accept = self.exit.accept.as_ref().map(|v| crate::header::header_text(v.as_bytes()));
                crate::media::negotiate(accept.as_deref(), op.produces)
                    .ok_or_else(|| self.exit.fail(Rejection::NotAcceptable(op.produces.to_vec())))?
            };
            // 415 before the body is read: its compressed bytes would decode as nonsense.
            check_encoding(request.headers()).map_err(|rejection| self.exit.fail(rejection))?;
            let limit = self.matched.body_limit;
            // 413 before the body is decoded: a declared length past the limit would only arrive to be refused. A client
            // that waits with `Expect: 100-continue` sends nothing; one that sends anyway is read on, so it reads the 413.
            // A body in memory arrived already: only one still to come has a length to refuse.
            let declared = request
                .body()
                .is_streamed()
                .then(|| request.headers().get(http::header::CONTENT_LENGTH)?.to_str().ok()?.parse::<usize>().ok())
                .flatten();
            if declared.is_some_and(|n| n > limit) {
                if !request.headers().contains_key(http::header::EXPECT) {
                    drop(request.body_mut().buffer(0).await);
                }
                return Err(self.exit.fail(Rejection::PayloadTooLarge(limit)));
            }
            // Every body but a binary or sequential one is buffered whole here once your layers let the request through.
            let takes = op.takes_body(request.headers());
            if !takes && let Err(e) = request.body_mut().buffer(limit).await {
                return Err(self.exit.fail(Rejection::unread_body(e, limit)));
            }
            // Before the body may move into the parameters; a streamed one counts as 0.
            self.exit.event.received(request.body().len());
            let taken = takes.then(|| std::mem::take(request.body_mut()));
            let context = Context::new(std::mem::take(request), self.exit.operation, self.matched.satisfied);
            Ok(Collected {
                captures,
                raw_query,
                query,
                taken,
                media,
                security: self.security,
                context,
                exit: self.exit,
            })
        }
    }
}

impl<'r, C, Id: Operation> Arrived<'r, C, Id> {
    /// Returns the request with who sent it as `security` finds it in what the server verified: `401` when it finds
    /// no one.
    ///
    /// # Errors
    /// The rejected request, which the error renderer of the server answers.
    pub fn signed_in<S>(
        self,
        security: impl FnOnce(C) -> Option<S>,
    ) -> Result<Arrived<'r, S, Id>, Box<RejectedRequest<Id>>> {
        let Self { routed, security: verified, exit, matched } = self;
        match security(verified) {
            Some(security) => Ok(Arrived { routed, security, exit, matched }),
            None => Err(exit.fail(Rejection::Unauthorized)),
        }
    }

    /// Returns the request of an operation without `security`: its handler gets `()` for who sent it.
    pub fn anonymous(self) -> Arrived<'r, (), Id> {
        let Self { routed, exit, matched, .. } = self;
        Arrived { routed, security: (), exit, matched }
    }
}

/// The parameters of an operation, decoded from the request that the server received. Generated code implements it for
/// the `Params` of each operation. `()` is the parameters of an operation that has none.
pub trait DecodeRequest: Sized {
    /// Returns the parameters of `incoming`. Decoding checks every keyword of the description.
    ///
    /// # Errors
    /// A value that breaks the description.
    fn decode_request(incoming: DecoderInput<'_>) -> Result<Self, Rejection>;
}

impl DecodeRequest for () {
    fn decode_request(_: DecoderInput<'_>) -> Result<Self, Rejection> {
        Ok(())
    }
}

/// The response of an operation, encoded as the HTTP response that the server sends. Generated code implements it for
/// the `Response` of each operation.
pub trait EncodeResponse {
    /// Returns the HTTP response in the media type that `Accept` chose: an index in [`OperationSpec::produces`].
    ///
    /// # Errors
    /// A body that does not encode.
    fn encode_response(self, media: usize) -> Result<Response, crate::ClientError>;
}

/// A request with its query parsed and its body read.
#[derive(Debug)]
pub struct Collected<'r, C, Id> {
    captures: &'r [&'r str],
    raw_query: &'r str,
    query: Vec<crate::params::Pair<'r>>,
    taken: Option<Body>,
    media: usize,
    security: C,
    context: Context<Id>,
    exit: Exit<Id>,
}

impl<C, Id: Operation> Collected<'_, C, Id> {
    /// Returns the request with its parameters and body decoded: the handler gets only valid parameters.
    ///
    /// # Errors
    /// The rejected request, which the error renderer of the server answers.
    pub fn decode<P: DecodeRequest>(self) -> Result<Decoded<P, C, Id>, Box<RejectedRequest<Id>>> {
        let Self { captures, raw_query, query, taken, media, security, context, exit } = self;
        let request = &context.request;
        let (body, stream) = match taken {
            Some(taken) => taken.into_parts(),
            None => (request.body().shared(), crate::ByteStream::default()),
        };
        let incoming = DecoderInput { request, captures, raw_query, query: &query, body, stream, media };
        match P::decode_request(incoming) {
            Ok(params) => Ok(Decoded { params, security, context, media, exit, sender: () }),
            Err(rejection) => Err(exit.fail(rejection)),
        }
    }
}

/// A request with its parameters and body decoded and checked.
#[derive(Debug)]
pub struct Decoded<P, C, Id, Sender = ()> {
    params: P,
    security: C,
    context: Context<Id>,
    media: usize,
    exit: Exit<Id>,
    sender: Sender,
}

impl<P, C, Id> Decoded<P, C, Id> {
    /// Returns the request with `sender`, which sends to the client of the WebSocket that the handshake opens.
    #[doc(hidden)]
    pub fn sending<Sender>(self, sender: Sender) -> Decoded<P, C, Id, Sender> {
        let Self { params, security, context, media, exit, .. } = self;
        Decoded { params, security, context, media, exit, sender }
    }
}

impl<P, C, Id: Operation, Sender> Decoded<P, C, Id, Sender> {
    /// Returns the response of `handle`, the method of your server `api` for the operation.
    ///
    /// # Errors
    /// The rejected request of the error of the handler.
    pub fn call<'a, A, R, F>(
        self,
        api: &'a A,
        handle: impl FnOnce(&'a A, HandlerRequest<P, C, Id, Sender>) -> F,
    ) -> impl Future<Output = Result<Handled<R, Id>, Box<RejectedRequest<Id>>>>
    where
        F: Future<Output = Result<R, ApiError>>,
    {
        let Self { params, security, context, media, exit, sender } = self;
        Handling {
            handled: handle(api, HandlerRequest { params, security, context, sender }),
            done: Some((media, exit)),
        }
    }
}

pin_project_lite::pin_project! {
    /// The handler of an operation running, and what its response is encoded with. It polls the handler's future where
    /// it was made: an `async` block would move it to a second place to await it.
    struct Handling<F, Id> {
        #[pin]
        handled: F,
        done: Option<(usize, Exit<Id>)>,
    }
}

impl<F, R, Id: Operation> Future for Handling<F, Id>
where
    F: Future<Output = Result<R, ApiError>>,
{
    type Output = Result<Handled<R, Id>, Box<RejectedRequest<Id>>>;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        let this = self.project();
        let result = std::task::ready!(this.handled.poll(cx));
        // Only once it has completed, which a future is not polled after.
        let Some((media, exit)) = this.done.take() else { return std::task::Poll::Pending };
        std::task::Poll::Ready(match result {
            Ok(response) => Ok(Handled { response, media, exit }),
            Err(e) => Err(exit.fail(Rejection::Handler(e))),
        })
    }
}

/// The response of your handler, not yet encoded.
#[derive(Debug)]
pub struct Handled<R, Id> {
    response: R,
    media: usize,
    exit: Exit<Id>,
}

impl<R, Id> Handled<R, Id> {
    /// Returns what the handler answered: the connection of a WebSocket handshake, which encodes to no response.
    #[doc(hidden)]
    pub fn into_inner(self) -> R {
        self.response
    }
}

impl<R: EncodeResponse, Id: Operation> Handled<R, Id> {
    /// Returns the HTTP response in the media type that `Accept` chose.
    ///
    /// # Errors
    /// The rejected request when the response does not encode.
    pub fn encode(self) -> Result<Response, Box<RejectedRequest<Id>>> {
        let Self { response, media, exit } = self;
        response.encode_response(media).map_err(|e| exit.fail(Rejection::Encode(e.to_string())))
    }
}

/// What a handler receives: the decoded parameters, who sent the request and the rest of the request.
#[derive(Debug)]
#[non_exhaustive]
pub struct HandlerRequest<P, S, Id, Sender = ()> {
    /// The parameters and the body, decoded and checked.
    pub params: P,
    /// What your `verify_` methods returned for the sender: `()` for an operation without `security`.
    pub security: S,
    /// The method, the headers and the rest of the request.
    pub context: Context<Id>,
    /// What sends to the client of the WebSocket that a handshake opens, also before the handshake method returns: `()`
    /// for any other request.
    pub sender: Sender,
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

#[cfg(test)]
mod tests {
    /// The error renderer gets the `Accept` of the request.
    #[test]
    fn the_accept_of_a_request_is_kept() {
        let mut headers = http::HeaderMap::new();
        headers.insert(http::header::ACCEPT, http::HeaderValue::from_static("application/xml"));
        assert_eq!(super::accept_of(&headers).as_ref().map(http::HeaderValue::as_bytes), Some(&b"application/xml"[..]));
    }

    /// A `HEAD` keeps the `Content-Length` that the response sets. Without one it gets the length of the body.
    #[test]
    fn a_head_keeps_a_declared_length() {
        let head = |declared: Option<&'static str>| {
            let mut resp = crate::message::body_response(http::StatusCode::OK, "text/plain", crate::Body::from("abc"));
            if let Some(n) = declared {
                resp.headers_mut().insert(http::header::CONTENT_LENGTH, http::HeaderValue::from_static(n));
            }
            let resp = super::for_method(&http::Method::HEAD, None, resp);
            (resp.headers()[http::header::CONTENT_LENGTH].clone(), resp.body().len())
        };
        assert_eq!(head(Some("5")), (http::HeaderValue::from_static("5"), 0));
        assert_eq!(head(None), (http::HeaderValue::from_static("3"), 0));
    }
    /// A server pings each quiet WebSocket client unless told otherwise: a client that vanished leaves no connection
    /// open.
    #[cfg(feature = "websocket")]
    #[test]
    fn a_server_pings_quiet_clients_by_default() {
        let config = super::Config::<super::TestOp>::default();
        assert_ne!(config.keepalive, crate::websocket::Keepalive::never());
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
    fn op(self) -> &'static OperationSpec {
        static OP: OperationSpec = OperationSpec {
            name: "update_product",
            method: "PUT",
            route: "/products/{id}",
            span: "PUT /products/{id}",
            security: &[],
            takes_body: &[],
            error_media: |_| &[],
            produces: &[],
            ranges: false,
            socket: false,
        };
        &OP
    }
}
