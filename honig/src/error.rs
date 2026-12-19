//! What a generated client call returns when it fails.

use std::fmt;

use serde::Serialize;
use serde_json::Value;

use crate::checks::Violation;
use crate::finite::Finite;

/// Client-side error of a generated operation call.
#[derive(Debug)]
#[non_exhaustive]
pub enum ClientError {
    /// The request could not be sent or the connection broke off (connection or TLS for example).
    Transport(String),
    /// A parameter or the body could not be encoded.
    Encode(String),
    /// A documented response does not fit its schema. `pointer` says where.
    Decode {
        /// HTTP status code of the response, `None` for a WebSocket message.
        status: Option<http::StatusCode>,
        /// What failed to decode.
        message: String,
        /// Raw response body.
        body: bytes::Bytes,
        /// JSON pointer of the value that failed (`/attachments/0/url`); empty for the whole body.
        pointer: String,
    },
    /// The status is declared but the response's `Content-Type` is none that the description declares for it.
    UnexpectedMediaType {
        /// HTTP status code.
        status: http::StatusCode,
        /// The response's `Content-Type`; empty when it sent none.
        media_type: String,
        /// The media types that the description declares joined with `, `.
        declared: String,
        /// Raw response body. It is empty for a stream because that is left unread.
        body: bytes::Bytes,
    },
    /// The operation declares the status neither as itself nor as a `default`.
    UnexpectedStatus {
        /// HTTP status code.
        status: http::StatusCode,
        /// Response headers, such as `Retry-After`, `Allow` or `WWW-Authenticate`.
        headers: http::HeaderMap,
        /// Raw response body. Its `Debug` shows it as text.
        body: bytes::Bytes,
    },
    /// A declared response that is no success of the operation: `into_result` returns it as an error.
    ErrorResponse {
        /// HTTP status code.
        status: http::StatusCode,
        /// The operation's `Error`. `downcast_ref::<ops::<operation>::Error>()` reaches it and its body.
        response: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A body went past this limit in bytes: a response or an item of a stream past the `max_body_bytes` of a client,
    /// or a request past the `max_body_bytes` of a server while it arrived.
    TooLarge(usize),
    /// The client has no credentials for any alternative of the `security` of an operation or a WebSocket handshake, so
    /// the request is not sent. The text lists the alternatives: schemes joined with `+` when one needs several, or with
    /// `or` when one can choose which one to send.
    MissingCredentials(String),
    /// A request that a server receives failed while its body arrived or decoded: `?` in a handler answers with the
    /// status of the [`Rejection`].
    Rejected(Rejection),
    /// A client's WebSocket opened again after this close frame, or after the connection broke off. The server has
    /// none of the state of the old connection: send again what set it up, such as a subscription.
    #[cfg(feature = "websocket")]
    Reconnected(Option<crate::close::CloseFrame>),
}

impl ClientError {
    /// Returns a transport failure from the error of the HTTP client or from a message. The message contains the error
    /// and each of its causes (`error sending request: connection closed before message completed`). The own message of
    /// an HTTP client often says only which step failed.
    pub(crate) fn transport<'e>(e: impl Into<Box<dyn std::error::Error + 'e>>) -> Self {
        let e = e.into();
        let mut message = e.to_string();
        let mut cause = e.source();
        while let Some(c) = cause {
            let text = c.to_string();
            // Some errors repeat their cause in their own message.
            if !message.ends_with(&text) {
                message.push_str(": ");
                message.push_str(&text);
            }
            cause = c.source();
        }
        Self::Transport(message)
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(m) => write!(f, "transport error: {m}"),
            Self::Encode(m) => write!(f, "cannot encode request: {m}"),
            Self::Decode { status: None, message, .. } => write!(f, "cannot decode message: {message}"),
            Self::Decode { status: Some(status), message, .. } => {
                write!(f, "cannot decode {} response: {message}", status.as_u16())
            }
            Self::UnexpectedMediaType { status, media_type, declared, .. } => {
                let sent = if media_type.is_empty() { "no Content-Type" } else { media_type.as_str() };
                write!(f, "unexpected media type in {} response: {sent}, declared {declared}", status.as_u16())
            }
            Self::UnexpectedStatus { status, body, .. } => {
                let text = String::from_utf8_lossy(body.get(..body.len().min(200)).unwrap_or_default());
                write!(f, "unexpected status {}: {text}", status.as_u16())
            }
            Self::ErrorResponse { response, .. } => write!(f, "{response}"),
            Self::TooLarge(limit) => write!(f, "body exceeds {limit} bytes"),
            Self::MissingCredentials(wanted) => write!(f, "the request needs credentials for {wanted}"),
            Self::Rejected(rejection) => write!(f, "{rejection}"),
            #[cfg(feature = "websocket")]
            Self::Reconnected(Some(close)) => write!(f, "the WebSocket opened again after close code {}", close.code()),
            #[cfg(feature = "websocket")]
            Self::Reconnected(None) => write!(f, "the WebSocket opened again after the connection broke off"),
        }
    }
}

impl std::error::Error for ClientError {}

/// The `ErrorResponse` of an operation that declares no failure: `?` on its `into_result` compiles and never returns.
impl From<std::convert::Infallible> for ClientError {
    fn from(never: std::convert::Infallible) -> Self {
        match never {}
    }
}

/// A parameter or body that its schema refuses before the request goes out.
impl From<crate::BuildError> for ClientError {
    fn from(error: crate::BuildError) -> Self {
        Self::Encode(error.to_string())
    }
}

/// The body of an error response: a type of an error schema of the description. The
/// generator implements it for each type that an error response declares, so a text alone is no body:
///
/// ```compile_fail
/// honig::ApiError::new(honig::http::StatusCode::CONFLICT, &"out of stock");
/// ```
///
/// Sealed: only generated code implements it.
///
/// ```compile_fail
/// #[derive(serde::Serialize)]
/// struct Refusal;
/// impl honig::ErrorBody for Refusal {}
/// ```
pub trait ErrorBody: Serialize + crate::sealed::Sealed {}

/// An error returned by a server implementation. Becomes a response through the server's `error_response`.
///
/// Its body goes out as it is, in the JSON media type that the description declares for the operation and status. An
/// error that the server made itself, such as a timeout, has none: `error_response` maps it, and the default sends RFC
/// 9457 problem details.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApiError {
    /// HTTP status code of the response.
    pub status: http::StatusCode,
    /// Headers that the error response carries: `WWW-Authenticate` on a 401 and `Retry-After` on a 429 or 503. Boxed:
    /// an `ApiError` stays small enough to return in a `Result` that clippy does not flag.
    pub headers: Box<http::HeaderMap>,
    /// The response body as JSON. `None` for an error that the server made itself, or a body that does not encode.
    pub body: Option<bytes::Bytes>,
    /// What went wrong when the server made the error itself. The default error response says it.
    pub(crate) detail: Option<String>,
    /// The message of an error of your own code that `?` converted. The span records it. The client never gets it.
    pub(crate) cause: Option<String>,
}

impl ApiError {
    /// Creates an error with this status and `body` encoded as JSON:
    /// `ApiError::new(StatusCode::NOT_FOUND, &types::Error::new("no such order"))`. The body is what the client
    /// gets, and what the span of the request records. A body that does not encode leaves the error without one.
    #[must_use]
    pub fn new(status: http::StatusCode, body: &impl ErrorBody) -> Self {
        let body = crate::json::to_vec(body, true).ok().map(Into::into);
        Self { status, headers: Box::default(), body, detail: None, cause: None }
    }

    /// Creates an error that the server made itself, with what went wrong.
    pub(crate) fn detailed(status: http::StatusCode, detail: impl Into<String>) -> Self {
        Self { status, headers: Box::default(), body: None, detail: Some(detail.into()), cause: None }
    }

    /// Returns the body as text, else what went wrong.
    pub(crate) fn text(&self) -> Option<String> {
        self.body.as_ref().map(|b| String::from_utf8_lossy(b).into_owned()).or_else(|| self.detail.clone())
    }

    /// Adds one more response header to the error: `ApiError::new(StatusCode::TOO_MANY_REQUESTS,
    /// &problem).with_header(header::RETRY_AFTER, HeaderValue::from_static("60"))`.
    #[must_use]
    pub fn with_header(mut self, name: http::HeaderName, value: http::HeaderValue) -> Self {
        self.headers.append(name, value);
        self
    }
}

/// Returns the `501` of an operation that the `Api` does not implement yet.
///
/// To leave a method out, set `server = { allow_unimplemented = true }` in the table of the module instead: the
/// generated default calls this.
#[must_use]
pub fn not_implemented() -> ApiError {
    ApiError::detailed(http::StatusCode::NOT_IMPLEMENTED, "not implemented")
}

/// Returns `ClientError::UnexpectedStatus`: the response has a status that the operation does not declare.
///
/// # Errors
///
/// Always.
pub fn unexpected_status<T>(head: http::response::Parts, body: bytes::Bytes) -> Result<T, ClientError> {
    Err(ClientError::UnexpectedStatus { status: head.status, headers: head.headers, body })
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.text() {
            Some(text) => write!(f, "{}: {text}", self.status.as_u16()),
            None => write!(f, "{}", self.status.as_u16()),
        }
    }
}

/// An `ApiError` as the error of a generic tower layer, such as the refusal of a `tower::filter::FilterLayer`. It comes
/// back as it was.
impl From<ApiError> for Box<dyn std::error::Error + Send + Sync> {
    fn from(e: ApiError) -> Self {
        Box::new(Refusal(e))
    }
}

/// An [`ApiError`] inside a boxed error of tower.
#[derive(Debug)]
struct Refusal(ApiError);

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Refusal {}

impl ApiError {
    /// Returns the error of a generic tower layer. So `Timeout`, `LoadShed` and `ConcurrencyLimit` fit between routing
    /// and the operations. An `ApiError` that a later layer returned passes through as it is. Any other error is
    /// `503 Service Unavailable`, such as a timeout or a shed request.
    #[cfg(feature = "server")]
    pub(crate) fn of_layer(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        match e.into().downcast::<Refusal>() {
            Ok(own) => own.0,
            Err(other) => Self::detailed(http::StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
        }
    }
}

/// Why the server answered with an error. Each rejection has its own status. The [`RejectedRequest`](crate::RejectedRequest) that the server's
/// `error_response` renders contains it (default: RFC 9457 `problem+json`).
///
/// A handler that consumes a request body as it arrives gets it as the error of a chunk or an item. `?` turns it into
/// an [`ApiError`] with the same status.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rejection {
    /// No route matches the path (404).
    NotFound,
    /// The path exists but the method does not (405). It lists the allowed methods.
    MethodNotAllowed(Vec<&'static str>),
    /// No operation of the API declares the method (501, RFC 9110 section 15.6.2).
    NotImplemented,
    /// The request target is not a path (400): `*` with a method other than `OPTIONS`, or the authority of a
    /// `CONNECT` (RFC 9112 section 3.2), or a target with a byte outside ASCII (RFC 3986 section 2).
    InvalidTarget,
    /// An HTTP/1.1 request has no `Host`, more than one, or one that is not a host and an optional port (400, RFC 9112
    /// section 3.2).
    InvalidHost,
    /// `Accept` matches none of the response media types the operation offers (406): those types.
    NotAcceptable(Vec<&'static str>),
    /// The request body exceeds the limit in bytes (413).
    PayloadTooLarge(usize),
    /// The `Content-Type` of the body is none that the operation declares: (sent, declared) (415).
    UnsupportedMediaType(String, String),
    /// The body has a `Content-Encoding` other than `identity`, which the server does not inflate: the coding sent
    /// (415, RFC 9110 section 15.5.16). A layer outside the server inflates it.
    UnsupportedEncoding(String),
    /// The body does not decode for a cause that points to no place in the request, such as a JSON body that is no JSON
    /// text (400).
    Decode(String),
    /// The body did not arrive. The connection broke or a timeout of yours passed. It carries why (400).
    Unreadable(String),
    /// What the request carries is wrong (400): a parameter or a value of the body that is missing, does not decode or
    /// breaks a constraint. The violation says where (`/query/limit`, `/body/sku`) and why. A request is refused at its
    /// first violation, so there is one.
    Invalid(Violation),
    /// No security requirement was satisfied (401).
    Unauthorized,
    /// A plain request to the address of a WebSocket: only a handshake opens it (426, RFC 9110 section 15.5.22). The
    /// response asks for `Upgrade: websocket`.
    UpgradeRequired,
    /// A WebSocket handshake from a web page of another site (403, RFC 6455 section 10.2): its `Origin` is not the
    /// server's own.
    CrossOrigin,
    /// One of your layers refused the request.
    Layer(ApiError),
    /// The handler returned `Err`.
    Handler(ApiError),
    /// The handler's response could not be encoded (500).
    Encode(String),
}

/// Converts a value to JSON. Failures become [`ClientError::Encode`].
pub fn to_value<T: Serialize + ?Sized>(v: &T) -> Result<Value, ClientError> {
    serde_json::to_value(Finite(v)).map_err(|e| ClientError::Encode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{ApiError, ClientError};

    /// An `ApiError` that a tower layer returns as its boxed error shows as the error itself.
    #[test]
    fn an_api_error_of_a_layer_shows_as_itself() {
        let refused = ApiError::detailed(http::StatusCode::FORBIDDEN, "the store is closed");
        let shown = refused.to_string();
        let boxed: Box<dyn std::error::Error + Send + Sync> = refused.into();
        assert_eq!(boxed.to_string(), shown);
    }

    /// `?` on a value that a handler built turns its schema's refusal into a `500`.
    #[test]
    fn a_value_that_its_schema_refuses_is_a_server_error() {
        let e = ApiError::from(crate::BuildError::value(crate::Keyword::Format, "`x` is not a valid uuid".to_owned()));
        assert_eq!(e.status, http::StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(e.detail.as_deref(), Some("`x` is not a valid uuid"));
    }

    #[derive(Debug)]
    struct Wrapped(std::io::Error);

    impl std::fmt::Display for Wrapped {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("error sending request")
        }
    }

    impl std::error::Error for Wrapped {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    fn message(e: ClientError) -> String {
        let ClientError::Transport(m) = e else { panic!("not a transport error: {e}") };
        m
    }

    #[test]
    fn a_transport_error_names_each_cause() {
        let e = Wrapped(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset by peer"));
        assert_eq!(message(ClientError::transport(e)), "error sending request: connection reset by peer");
    }

    #[test]
    fn an_unexpected_status_shows_its_body_as_text_in_debug() {
        let e = ClientError::UnexpectedStatus {
            status: http::StatusCode::NOT_FOUND,
            headers: http::HeaderMap::new(),
            body: bytes::Bytes::from_static(b"{\"a\":1}"),
        };
        assert_eq!(format!("{e:?}"), r#"UnexpectedStatus { status: 404, headers: {}, body: b"{\"a\":1}" }"#);
    }

    #[test]
    fn a_transport_error_takes_a_message() {
        assert_eq!(message(ClientError::transport("no route")), "no route");
        assert_eq!(message(ClientError::transport(String::from("no route"))), "no route");
    }

    #[test]
    fn an_api_error_shows_its_status_and_body() {
        let problem = crate::Problem::new(http::StatusCode::CONFLICT, "taken");
        let e = crate::reject::problem_error(problem);
        assert_eq!(e.to_string(), r#"409: {"type":"about:blank","title":"Conflict","status":409,"detail":"taken"}"#);
    }
}
