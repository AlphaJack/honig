//! The operations of a generated API as the server routes and serves them. The span of a request and the steps of
//! serving both refer to them.

use crate::auth::Requirement;

/// An operation of a generated API.
///
/// The generated `Operation` enum implements it: one variant per operation. Your code matches on that enum. A layer
/// meant for any API is generic over this trait and identifies the operation in its logs and metrics with
/// [`Operation::name`].
pub trait Operation: crate::sealed::Sealed + Copy + Eq + std::fmt::Debug + Send + Sync + 'static {
    /// Returns how the server routes and serves the operation.
    #[doc(hidden)]
    fn op(self) -> &'static OperationSpec;

    /// Returns the operation's name in the generated code (`get_order`).
    fn name(self) -> &'static str {
        self.op().name
    }

    /// Returns the path template (`/orders/{orderId}`) or the name of the webhook.
    fn route(self) -> &'static str {
        self.op().route
    }
}

/// The JSON media types that the description declares for the error body of an operation and status.
pub type ErrorMedia = fn(http::StatusCode) -> &'static [&'static str];

/// Declares no media type for an error body: it goes out as `application/json`.
const fn no_error_media(_: http::StatusCode) -> &'static [&'static str] {
    &[]
}

/// One operation as the server routes and serves it.
#[derive(Debug)]
pub struct OperationSpec {
    /// The operation's name in the generated code (`get_order`).
    pub name: &'static str,
    /// HTTP method in upper case.
    pub method: &'static str,
    /// The path template or the name of the webhook.
    pub route: &'static str,
    /// The span name OpenTelemetry's HTTP conventions give it (`GET /orders/{orderId}`).
    pub span: &'static str,
    /// Security requirements (OR of ANDs); empty when the operation needs none.
    pub security: &'static [&'static [Requirement]],
    /// The media types of a request body, most specific first, each with whether it moves into the parameters: the
    /// first that matches the `Content-Type` of the request decides. A binary or sequential body moves and does not
    /// stay in the request of the [`Context`](crate::Context). It reaches the handler as it arrives
    /// ([`Blob::is_streamed`](crate::Blob::is_streamed) and an arriving [`Items`](crate::Items)). The server
    /// buffers every other body whole first. Empty when every body is buffered.
    pub takes_body: &'static [(&'static str, bool)],
    /// The media types of its error bodies by status.
    pub error_media: ErrorMedia,
    /// The media types of its success responses in the order of the description. `Accept` chooses among them (406
    /// when it accepts none). Empty when they have no body.
    pub produces: &'static [&'static str],
    /// The server answers `Range` with one byte range of the success response. This is a `GET` with a binary success
    /// response that declares no `206` and no `Range` parameter of its own.
    pub ranges: bool,
    /// The handshake of a WebSocket. A request that upgrades sends the frames of the connection as its body, which no
    /// body limit stops.
    pub socket: bool,
}

/// Returns the [`OperationSpec`] of the path operation of module `$m` from its `NAME`, `METHOD` and `PATH`, with the span
/// `METHOD PATH` joined when the crate builds: `OperationSpec { security: .., ..op!(ops::create_export) }`.
#[macro_export]
#[doc(hidden)]
macro_rules! op {
    ($($m:ident)::+) => {{
        const LEN: usize = $($m)::+::METHOD.len() + 1 + $($m)::+::PATH.len();
        static SPAN: [u8; LEN] = $crate::__private::span_bytes($($m)::+::METHOD, $($m)::+::PATH);
        $crate::__private::OperationSpec::new(
            $($m)::+::NAME,
            $($m)::+::METHOD,
            $($m)::+::PATH,
            $crate::__private::span_text(&SPAN),
        )
    }};
}

/// Returns `method` and `path` joined by a space, for a span name that [`op!`](crate::op) builds when the crate builds.
#[must_use]
pub const fn span_bytes<const N: usize>(method: &str, path: &str) -> [u8; N] {
    let (method, path) = (method.as_bytes(), path.as_bytes());
    let mut out = [b' '; N];
    let (head, tail) = out.split_at_mut(method.len());
    head.copy_from_slice(method);
    let (_, rest) = tail.split_at_mut(1);
    rest.split_at_mut(path.len()).0.copy_from_slice(path);
    out
}

/// Returns `bytes` as text when the crate builds: [`span_bytes`] of two `&str` is always UTF-8.
///
/// # Panics
///
/// When `bytes` is not UTF-8. [`op!`](crate::op) calls it in a `static`, so that fails the build.
#[must_use]
#[expect(clippy::panic, reason = "a panic in a static is a compile error")]
pub const fn span_text(bytes: &'static [u8]) -> &'static str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("a span joins two texts"),
    }
}

impl OperationSpec {
    /// Returns the operation with no security, a body buffered whole, no success body and no ranges: the start of
    /// `OperationSpec { takes_body: &[("*/*", true)], ..OperationSpec::new(..) }`.
    #[must_use]
    pub const fn new(name: &'static str, method: &'static str, route: &'static str, span: &'static str) -> Self {
        Self {
            name,
            method,
            route,
            span,
            security: &[],
            takes_body: &[],
            error_media: no_error_media,
            produces: &[],
            ranges: false,
            socket: false,
        }
    }

    /// Does a request body with these `headers` move into the parameters as it arrives?
    pub(crate) fn takes_body(&self, headers: &http::HeaderMap) -> bool {
        if self.takes_body.is_empty() {
            return false;
        }
        let content_type = crate::message::content_type_of(headers);
        self.takes_body
            .iter()
            .find(|(media, _)| crate::media::media_matches(content_type, media))
            .is_some_and(|(_, t)| *t)
    }
}

#[cfg(test)]
mod tests {
    mod get_order {
        pub(super) const NAME: &str = "get_order";
        pub(super) const METHOD: &str = "GET";
        pub(super) const PATH: &str = "/orders/{id}";
    }

    #[test]
    fn op_joins_the_span_from_the_module() {
        let op = crate::op!(get_order);
        assert_eq!((op.name, op.method, op.route, op.span), ("get_order", "GET", "/orders/{id}", "GET /orders/{id}"));
    }

    #[test]
    fn an_operation_gives_its_route() {
        use super::Operation as _;
        assert_eq!(crate::server::serve::TestOp.route(), "/products/{id}");
    }
}
