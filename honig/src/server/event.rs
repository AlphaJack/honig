//! The span of a request and the handler's view of the request.

use crate::server::auth::{PresentedCredentials, schemes};
use crate::{Rejection, Response, message::path_and_query, server::operation::OperationSpec};
use std::net::SocketAddr;

/// The span of one request. The server records the facts of the request on it as they become known: a `tracing` layer
/// of yours sees them when the span closes.
///
/// The fields follow the HTTP server conventions of OpenTelemetry where they have a name there.
#[derive(Debug, Clone)]
pub(crate) struct Event(tracing::Span);

/// Returns the name of `method` in the span: a method of RFC 9110 or `PATCH`, the operation's own
/// (`additionalOperations`, such as `PROPFIND`), or `_OTHER`. So a client cannot fill the logs with names of its own.
fn method_name<'m>(method: &'m http::Method, op: Option<&OperationSpec>) -> &'m str {
    use http::Method;
    const KNOWN: [Method; 9] = [
        Method::GET,
        Method::HEAD,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::CONNECT,
        Method::OPTIONS,
        Method::TRACE,
        Method::PATCH,
    ];
    let own = op.is_some_and(|o| o.method == method.as_str());
    if own || KNOWN.contains(method) { method.as_str() } else { "_OTHER" }
}

impl Event {
    /// Opens the span of a request for `op`, or of a request that no operation matches.
    pub(crate) fn new(op: Option<&OperationSpec>, method: &http::Method) -> Self {
        let method = method_name(method, op);
        Self(tracing::info_span!(
            "request",
            "otel.name" = op.map_or(method, |op| op.span),
            "otel.kind" = "server",
            "otel.status_code" = tracing::field::Empty,
            "http.request.method" = method,
            "http.route" = op.map(|op| op.route),
            "http.response.status_code" = tracing::field::Empty,
            "http.request.body.size" = tracing::field::Empty,
            "http.response.body.size" = tracing::field::Empty,
            "error.type" = tracing::field::Empty,
            "error.detail" = tracing::field::Empty,
            operation = op.map(|op| op.name),
            schemes = tracing::field::Empty,
            scopes = tracing::field::Empty,
            violations = tracing::field::Empty,
        ))
    }

    /// Returns the span.
    pub(crate) const fn span(&self) -> &tracing::Span {
        &self.0
    }

    /// Records why the request was refused: its kind, the body or detail of an `ApiError`, and how many violations
    /// it carries.
    pub(crate) fn fail(&self, rejection: &Rejection) {
        self.0.record("error.type", rejection.name());
        if let Rejection::Layer(e) | Rejection::Handler(e) = rejection
            && let Some(text) = e.text().or_else(|| e.cause.clone())
        {
            self.0.record("error.detail", text);
        }
        let violations = rejection.violations().len();
        if violations > 0 {
            self.0.record("violations", violations);
        }
    }

    /// Records the message of a panic of the operation as an error event in the span.
    pub(crate) fn panicked(&self, message: &str) {
        tracing::error!(parent: &self.0, panic = message, "the operation panicked");
    }

    /// Records the granted schemes and required scopes, each list separated by spaces.
    pub(crate) fn security(&self, satisfied: &PresentedCredentials) {
        if self.0.is_disabled() {
            return;
        }
        let schemes = schemes(&satisfied.auth);
        if !schemes.is_empty() {
            self.0.record("schemes", schemes.join(" "));
        }
        let scopes: Vec<&str> = satisfied.scopes().collect();
        if !scopes.is_empty() {
            self.0.record("scopes", scopes.join(" "));
        }
    }

    /// Records the size of the request body the server received (a streamed one counts as 0).
    pub(crate) fn received(&self, request_bytes: usize) {
        self.0.record("http.request.body.size", request_bytes);
    }

    /// Records the status and the response size, and names the trace of the request in `server-timing`.
    pub(crate) fn finish(&self, mut resp: Response) -> Response {
        crate::trace_context::name_trace(&self.0, &mut resp);
        let status = resp.status();
        self.0.record("http.response.status_code", status.as_u16());
        self.0.record("http.response.body.size", resp.body().len());
        if status.is_server_error() {
            self.0.record("otel.status_code", "ERROR");
        }
        resp
    }
}

/// What a server implementation sees about the request.
///
/// Its accessors are the one way to the request: the request itself is private.
///
/// ```compile_fail
/// fn method(ctx: &honig::Context) -> &honig::http::Method {
///     ctx.request.method()
/// }
/// ```
///
/// Its `Debug` shows the method, the path, the schemes of the credentials and the operation, and no header, query or
/// credential.
#[non_exhaustive]
pub struct Context<Id = ()> {
    /// The request as received. An operation that consumes its body finds it empty here.
    pub(crate) request: crate::Request,
    /// Credentials of the satisfied security requirements with their scheme: get them with the generated
    /// `server::credentials` or with [`Presents::presented`](crate::Presents::presented).
    pub(crate) auth: Vec<(crate::auth::Scheme, String)>,
    /// The operation being served: one variant of the generated `Operation`.
    pub operation: Id,
}

impl<Id: std::fmt::Debug> std::fmt::Debug for Context<Id> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("method", self.request.method())
            .field("path", &self.request.uri().path())
            .field("schemes", &schemes(&self.auth))
            .field("operation", &self.operation)
            .finish_non_exhaustive()
    }
}

impl<Id> Context<Id> {
    /// Creates context of a request for `operation` with the credentials that satisfied
    /// its security requirement.
    #[doc(hidden)]
    pub fn new(req: crate::Request, operation: Id, satisfied: PresentedCredentials) -> Self {
        Self { request: req, auth: satisfied.auth, operation }
    }

    /// Returns the value of type `T` that the server framework or a tower layer attached to the request. Examples are a
    /// `tower_sessions::Session` and a verified user.
    #[must_use]
    pub fn extension<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.request.extensions().get()
    }

    /// Returns HTTP method in upper case.
    pub fn method(&self) -> &str {
        self.request.method().as_str()
    }

    /// Returns the path and query string as received.
    pub fn path(&self) -> &str {
        path_and_query(self.request.uri())
    }

    /// Returns the request's headers.
    #[must_use]
    pub fn headers(&self) -> &http::HeaderMap {
        self.request.headers()
    }

    /// Returns the address of the client: a [`ClientAddr`] that a layer of yours set, else the address of the
    /// connection when the framework knows it.
    pub fn client_addr(&self) -> Option<SocketAddr> {
        client_addr(&self.request)
    }
}

/// The address of the client that a layer of yours found.
///
/// A layer finds it in the `Forwarded` header of a proxy that you trust, for example. [`client_addr`] returns it before the
/// address of the connection, which behind a proxy is the proxy's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientAddr(pub SocketAddr);

/// Returns the address of the client: a [`ClientAddr`] in the request extensions, else the `ConnectInfo<SocketAddr>`
/// of axum, else a `SocketAddr` in the request extensions.
pub fn client_addr<B>(req: &http::Request<B>) -> Option<SocketAddr> {
    let extensions = req.extensions();
    if let Some(ClientAddr(addr)) = extensions.get() {
        return Some(*addr);
    }
    #[cfg(feature = "axum")]
    {
        use axum::extract::{ConnectInfo, connect_info::MockConnectInfo};
        if let Some(addr) = extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0)
            .or_else(|| extensions.get::<MockConnectInfo<SocketAddr>>().map(|m| m.0))
        {
            return Some(addr);
        }
    }
    extensions.get().copied()
}

#[cfg(test)]
mod tests {
    use super::method_name;

    /// The span names a method of the standard or of the operation, and `_OTHER` for any other.
    #[test]
    fn the_span_names_only_known_methods() {
        let named = |method: &str| method_name(&http::Method::from_bytes(method.as_bytes()).unwrap(), None).to_owned();
        assert_eq!(named("POST"), "POST");
        assert_eq!(named("PROPFIND"), "_OTHER");
    }

    fn context() -> super::Context {
        let mut request = crate::message::new_request("PUT", "/a?b=1".to_owned(), vec![]).unwrap();
        let addr: std::net::SocketAddr = "127.0.0.1:9".parse().unwrap();
        request.extensions_mut().insert(super::ClientAddr(addr));
        super::Context { request, auth: vec![], operation: () }
    }

    #[test]
    fn a_context_gives_the_method_path_and_client_of_its_request() {
        let ctx = context();
        assert_eq!((ctx.method(), ctx.path()), ("PUT", "/a?b=1"));
        assert_eq!(ctx.client_addr(), Some("127.0.0.1:9".parse().unwrap()));
    }

    /// Collects the fields recorded into the span of a request.
    #[derive(Clone, Default)]
    struct Recorded(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    impl tracing::field::Visit for Recorded {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0.lock().unwrap().push(format!("{}={value:?}", field.name()));
        }
    }

    impl tracing::Subscriber for Recorded {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
            values.record(&mut self.clone());
        }
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, _: &tracing::Event<'_>) {}
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// Returns the fields that `record` recorded into the span of a request.
    fn recorded(record: impl FnOnce(&super::Event)) -> Vec<String> {
        let fields = Recorded::default();
        tracing::subscriber::with_default(fields.clone(), || record(&super::Event::new(None, &http::Method::GET)));
        fields.0.lock().unwrap().clone()
    }

    /// A refusal without violations records none. The schemes and scopes that passed are recorded, and only those.
    #[test]
    fn the_span_records_what_the_request_has() {
        assert_eq!(recorded(|e| e.fail(&crate::Rejection::InvalidHost)), ["error.type=\"bad_request\""]);
        let passed = crate::server::auth::PresentedCredentials {
            auth: vec![(crate::auth::Scheme::Bearer("pat"), "t".to_owned())],
            alternative: &[(crate::auth::Scheme::Bearer("pat"), &["read"])],
        };
        assert_eq!(recorded(|e| e.security(&passed)), ["schemes=\"pat\"", "scopes=\"read\""]);
        assert!(recorded(|e| e.security(&crate::server::auth::PresentedCredentials::default())).is_empty());
    }
}
