//! What a server answers to a request it rejects.

use std::fmt;

use serde_json::{Map, Value};

use crate::{ApiError, ClientError, Response, checks::Violation, message::Message};

/// Request bodies larger than this get `413` from the server adapters
/// unless the server's `max_body_bytes` says otherwise.
pub const BODY_LIMIT: usize = 16 << 20;

/// Why the server answered with an error. Each rejection has its own status. The [`RejectedRequest`] that the server's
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
    /// `Accept` matches none of the response media types the operation offers (406): those types.
    NotAcceptable(Vec<&'static str>),
    /// The request body exceeds the limit in bytes (413).
    PayloadTooLarge(usize),
    /// The `Content-Type` of the body is none that the operation declares: (sent, declared) (415).
    UnsupportedMediaType(String, String),
    /// The body does not decode for a cause that points to no place in the request (400).
    Decode(String),
    /// The body did not arrive. The connection broke or a timeout of yours passed. It carries why (400).
    Unreadable(String),
    /// What the request carries is wrong (400): a parameter or a value of the body that is missing, does not decode or
    /// breaks a constraint. The violation says where (`/query/limit`, `/body/sku`) and why. A request is refused at its
    /// first violation, so there is one.
    Invalid(Violation),
    /// No security requirement was satisfied (401).
    Unauthorized,
    /// One of your layers refused the request.
    Layer(ApiError),
    /// The handler returned `Err`.
    Handler(ApiError),
    /// The handler's response could not be encoded (500).
    Encode(String),
}

/// Appends a header that a rejection carries. One that is not a valid header is left out.
fn add_header(r: &mut Response, name: &str, value: std::borrow::Cow<'static, str>) {
    // The response still goes out without it: such a header cannot be written on the wire.
    r.set_header(name, value).ok();
}

/// Returns the `Allow` of a path: its methods and `OPTIONS`, which the server answers itself where the path declares
/// none.
pub(crate) fn allow_header(allow: &[&str]) -> String {
    let mut methods = allow.join(", ");
    if !allow.contains(&"OPTIONS") {
        methods.push_str(", OPTIONS");
    }
    methods
}

/// Returns the reason phrase of a status or else `Error`.
fn reason_phrase(status: u16) -> &'static str {
    crate::status::reason(status).unwrap_or("Error")
}

impl Rejection {
    /// Returns a response with the status and the headers that the rejection carries. That is `Allow` for 405 and the
    /// headers of the [`ApiError`] that a layer or your handler returned.
    pub fn response_head(&self) -> Response {
        let mut r = crate::message::new_response(self.status());
        match self {
            Self::MethodNotAllowed(allow) => add_header(&mut r, "Allow", allow_header(allow).into()),
            Self::Layer(e) | Self::Handler(e) => {
                r.headers_mut().extend(e.headers.as_ref().clone());
            }
            Self::NotFound
            | Self::NotAcceptable(_)
            | Self::PayloadTooLarge(_)
            | Self::UnsupportedMediaType(..)
            | Self::Decode(_)
            | Self::Unreadable(_)
            | Self::Invalid(_)
            | Self::Unauthorized
            | Self::Encode(_) => {}
        }
        r
    }

    /// Returns the violations that the rejection carries: one for [`Rejection::Invalid`], none otherwise.
    pub(crate) fn violations(&self) -> &[Violation] {
        if let Self::Invalid(v) = self { std::slice::from_ref(v) } else { &[] }
    }

    /// Returns [`Rejection::Invalid`] with one violation: `location` is a JSON pointer into the request (`/query/limit`).
    #[must_use]
    pub fn invalid(location: impl Into<String>, message: impl Into<String>) -> Self {
        let message = message.into();
        Self::Invalid(Violation::new(location, crate::violation::keyword_of(&message), message))
    }

    /// Returns the response for an [`ApiError`] that carries its own body. It goes out as it is, in `media`.
    pub fn own_response(&self, media: &'static str) -> Option<Response> {
        let (Self::Layer(e) | Self::Handler(e)) = self else { return None };
        let bytes = e.body.clone()?;
        let mut r = self.response_head();
        r.set_body(media, bytes);
        Some(r)
    }

    /// Returns the name of the rejection as the request span records it in `error.type` (`not_found`). A refusal of one of
    /// your layers is `unauthorized` or `forbidden` for that status, else `layer_error`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::MethodNotAllowed(_) => "method_not_allowed",
            Self::NotAcceptable(_) => "not_acceptable",
            Self::PayloadTooLarge(_) => "payload_too_large",
            Self::UnsupportedMediaType(..) => "unsupported_media_type",
            Self::Decode(_) | Self::Unreadable(_) => "bad_request",
            Self::Invalid(_) => "invalid",
            Self::Unauthorized => "unauthorized",
            Self::Layer(e) if e.status == http::StatusCode::UNAUTHORIZED => "unauthorized",
            Self::Layer(e) if e.status == http::StatusCode::FORBIDDEN => "forbidden",
            Self::Layer(_) => "layer_error",
            Self::Handler(_) => "api_error",
            Self::Encode(_) => "encode_error",
        }
    }

    /// Returns the HTTP status.
    #[must_use]
    pub fn status(&self) -> http::StatusCode {
        use http::StatusCode as S;
        match self {
            Self::NotFound => S::NOT_FOUND,
            Self::MethodNotAllowed(_) => S::METHOD_NOT_ALLOWED,
            Self::NotAcceptable(_) => S::NOT_ACCEPTABLE,
            Self::PayloadTooLarge(_) => S::PAYLOAD_TOO_LARGE,
            Self::UnsupportedMediaType(..) => S::UNSUPPORTED_MEDIA_TYPE,
            Self::Decode(_) | Self::Unreadable(_) | Self::Invalid(_) => S::BAD_REQUEST,
            Self::Unauthorized => S::UNAUTHORIZED,
            Self::Layer(e) | Self::Handler(e) => e.status,
            Self::Encode(_) => S::INTERNAL_SERVER_ERROR,
        }
    }

    /// Returns human-readable detail if there is any.
    pub fn detail(&self) -> Option<String> {
        match self {
            Self::NotFound | Self::Unauthorized | Self::MethodNotAllowed(_) => None,
            Self::Layer(e) | Self::Handler(e) => e.text(),
            Self::NotAcceptable(_)
            | Self::PayloadTooLarge(_)
            | Self::UnsupportedMediaType(..)
            | Self::Decode(_)
            | Self::Unreadable(_)
            | Self::Invalid(_)
            | Self::Encode(_) => Some(self.to_string()),
        }
    }

    /// Returns RFC 9457 problem details: `type`, `title`, `status` and `detail`. Also `errors` for
    /// [`Rejection::Invalid`]. The headers of the rejection (`Allow` for 405) go with it.
    #[must_use]
    pub fn problem(&self) -> Problem {
        let status = self.status().as_u16();
        Problem {
            r#type: "about:blank".to_owned(),
            title: reason_phrase(status).to_owned(),
            status,
            detail: self.detail(),
            instance: None,
            errors: self.violations().iter().map(ProblemError::of).collect(),
            headers: self.response_head().headers().clone(),
        }
    }
}

/// RFC 9457 problem details, the body of `application/problem+json`. [`RejectedRequest::problem`] returns the one the
/// server would send. Change a member and send it with [`Problem::into_response`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
///
/// A later version may add a member, so build one with [`Problem::new`]:
///
/// ```compile_fail
/// let _ = honig::Problem { r#type: String::new(), title: String::new(), status: 400, detail: None, instance: None, errors: vec![], headers: Default::default() };
/// ```
#[non_exhaustive]
pub struct Problem {
    /// A URI that identifies the problem type. `about:blank`: the problem is what the status says.
    pub r#type: String,
    /// The reason phrase of the status.
    pub title: String,
    /// The HTTP status.
    pub status: u16,
    /// What went wrong in this occurrence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// A URI that identifies this occurrence, such as a request ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// An extension member: where and why the request is invalid.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ProblemError>,
    /// The headers of the response, such as `Allow` of a 405. Not part of the body.
    #[serde(skip)]
    pub headers: http::HeaderMap,
}

/// One entry of the `errors` extension member of a [`Problem`]: the shape of the validation example of RFC 9457
/// (section 3).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ProblemError {
    /// Why the value is invalid.
    pub detail: String,
    /// A JSON Pointer in its URI fragment form: into the request content for a value of the body (`#/sku`), into the
    /// request otherwise (`#/query/limit`).
    pub pointer: String,
}

impl ProblemError {
    fn of(v: &Violation) -> Self {
        let pointer = match v.instance_location.strip_prefix("/body") {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("#{rest}"),
            _ => format!("#{}", v.instance_location),
        };
        Self { detail: v.message.clone(), pointer }
    }
}

impl Problem {
    /// Returns the problem of `status` with what went wrong: `about:blank`, its reason phrase as the title.
    #[must_use]
    pub fn new(status: http::StatusCode, detail: impl Into<String>) -> Self {
        let status = status.as_u16();
        Self {
            r#type: "about:blank".to_owned(),
            title: reason_phrase(status).to_owned(),
            status,
            detail: Some(detail.into()),
            instance: None,
            errors: vec![],
            headers: http::HeaderMap::new(),
        }
    }

    /// Returns the response: the status, the headers and the problem as `application/problem+json`.
    #[must_use]
    pub fn into_response(self) -> Response {
        let mut r = crate::message::new_response(crate::status::status_of(self.status));
        let body = serde_json::to_vec(&self).unwrap_or_default();
        *r.headers_mut() = self.headers;
        r.set_body("application/problem+json", body);
        r
    }
}

/// What a member of the description's error body receives from a [`Rejection`]: a member of RFC 9457 `problem+json`
/// by its name in the RFC, or a required `const`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemMember {
    /// `status`: the HTTP status.
    Status,
    /// `title`: the reason phrase.
    Title,
    /// `detail`: what went wrong.
    Detail,
    /// `type`: `about:blank`.
    Type,
    /// A required `const`: its one value, as JSON text.
    Const(&'static str),
}

/// Returns the error whose body is the problem, with its status and headers. A status that is no HTTP status is `500`.
/// The generated `Problem` of an API whose description declares no error schema calls it.
#[must_use]
pub fn problem_error(problem: Problem) -> ApiError {
    let status = http::StatusCode::from_u16(problem.status).unwrap_or(http::StatusCode::INTERNAL_SERVER_ERROR);
    let body = serde_json::to_vec(&problem).ok().map(Into::into);
    ApiError { status, headers: Box::new(problem.headers), body, detail: None, cause: None }
}

/// The error schema of the description as [`Rejection::in_schema`] fills it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProblemSchema {
    /// Media type of the error response.
    pub media: &'static str,
    /// (property, what it receives). None: a `text/*` string body that contains the detail and nothing else.
    pub fields: &'static [(&'static str, ProblemMember)],
    /// The schema accepts properties it does not declare: validation details go in `violations` when no field
    /// lists them.
    pub open: bool,
}

impl ProblemSchema {
    /// Creates the error schema that a description declares. Generated code builds it.
    #[doc(hidden)]
    #[must_use]
    pub const fn new(media: &'static str, fields: &'static [(&'static str, ProblemMember)], open: bool) -> Self {
        Self { media, fields, open }
    }
}

impl Rejection {
    /// Returns the rejection in the description's own error schema.
    pub fn in_schema(&self, schema: &ProblemSchema) -> Response {
        let status = self.status().as_u16();
        let detail = self.detail().unwrap_or_else(|| reason_phrase(status).to_owned());
        if schema.fields.is_empty() {
            let mut r = self.response_head();
            r.set_body(schema.media, detail.into_bytes());
            return r;
        }
        let violations = self.violations();
        let mut o = Map::new();
        for (name, field) in schema.fields {
            let v = match field {
                ProblemMember::Status => Value::from(status),
                ProblemMember::Title => Value::String(reason_phrase(status).into()),
                ProblemMember::Detail => Value::String(detail.clone()),
                ProblemMember::Type => Value::String("about:blank".into()),
                ProblemMember::Const(json) => serde_json::from_slice(json.as_bytes()).unwrap_or_default(),
            };
            o.insert((*name).to_owned(), v);
        }
        // An extension member of RFC 9457, where the body accepts members that it does not declare.
        if schema.open && !violations.is_empty() {
            o.insert("errors".into(), errors_member(violations));
        }
        let mut r = self.response_head();
        r.set_body(schema.media, serde_json::to_vec(&Value::Object(o)).unwrap_or_default());
        r
    }
}

/// Returns the violation of a request body that does not decode at `pointer`, which is relative to the body. A missing
/// field is reported at its own path as `is required`, and an undeclared one under `additionalProperties: false` as
/// `is not allowed`, as validation reports them.
fn decode_violation(pointer: &str, why: &str) -> Violation {
    let at = |field: &str| format!("/body{pointer}/{}", field.replace('~', "~0").replace('/', "~1"));
    let keyword = crate::violation::keyword_of(why);
    if let Some(field) = why.strip_prefix("missing field `").and_then(|rest| rest.strip_suffix('`')) {
        return Violation::new(at(field), keyword, "is required");
    }
    if let Some((field, _)) = why.strip_prefix("unknown field `").and_then(|rest| rest.split_once('`')) {
        return Violation::new(at(field), keyword, "is not allowed (additionalProperties)");
    }
    Violation::new(format!("/body{pointer}"), keyword, why)
}

/// Returns the `errors` extension member of a problem.
fn errors_member(violations: &[Violation]) -> Value {
    serde_json::to_value(violations.iter().map(ProblemError::of).collect::<Vec<_>>()).unwrap_or_default()
}

impl Rejection {
    /// Returns `413` past `limit`. `400` when the body did not arrive.
    #[must_use]
    pub fn unread_body(e: crate::source::BodyError, limit: usize) -> Self {
        match e {
            crate::source::BodyError::TooLarge => Self::PayloadTooLarge(limit),
            crate::source::BodyError::Unreadable(why) => Self::Unreadable(why),
        }
    }
}

/// Is the `Content-Type` of the body one that the operation declares? A request that states none passes. Many clients
/// leave it out. The body then decodes or not on its own.
///
/// # Errors
/// [`Rejection::UnsupportedMediaType`] with what was sent and what is accepted.
pub fn check_media(actual: &str, declared: &[&str]) -> Result<(), Rejection> {
    if crate::media::declared_media(actual, declared) {
        return Ok(());
    }
    Err(Rejection::UnsupportedMediaType(actual.to_owned(), declared.join(", ")))
}

impl From<ClientError> for Rejection {
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Decode { status: None, pointer, message, .. } => {
                Self::Invalid(decode_violation(&pointer, &message))
            }
            ClientError::Transport(why) => Self::Unreadable(why),
            ClientError::TooLarge(limit) => Self::PayloadTooLarge(limit),
            other @ (ClientError::Encode(_)
            | ClientError::Decode { .. }
            | ClientError::UnexpectedMedia { .. }
            | ClientError::UnexpectedStatus { .. }
            | ClientError::ErrorResponse { .. }
            | ClientError::MissingCredentials(_)) => Self::Decode(other.to_string()),
        }
    }
}

/// `?` on any error of your own code: `500 Internal Server Error`. The span of the request records the message, and
/// the client gets none of it. A [`BuildError`](crate::BuildError) is `500` with what its schema refuses. A
/// [`Rejection`] or a [`ClientError`] of a body still arriving keeps its status.
impl<E: std::error::Error + Send + Sync + 'static> From<E> for ApiError {
    fn from(e: E) -> Self {
        let mut slot = Some(e);
        let any: &mut dyn std::any::Any = &mut slot;
        if let Some(rejection) = any.downcast_mut::<Option<Rejection>>().and_then(Option::take) {
            return rejection.into_error();
        }
        if let Some(client) = any.downcast_mut::<Option<ClientError>>().and_then(Option::take) {
            return Rejection::from(client).into_error();
        }
        if let Some(built) = any.downcast_mut::<Option<crate::BuildError>>().and_then(Option::take) {
            return Self::detailed(http::StatusCode::INTERNAL_SERVER_ERROR, built.to_string());
        }
        let cause = slot.map(|e| e.to_string());
        Self { cause, ..Self::detailed(http::StatusCode::INTERNAL_SERVER_ERROR, "internal error") }
    }
}

impl Rejection {
    /// Returns the error of your layer or handler as it was. Any other rejection with its status and detail.
    pub(crate) fn into_error(self) -> ApiError {
        match self {
            Self::Layer(e) | Self::Handler(e) => e,
            other @ (Self::NotFound
            | Self::MethodNotAllowed(_)
            | Self::NotAcceptable(_)
            | Self::PayloadTooLarge(_)
            | Self::UnsupportedMediaType(..)
            | Self::Decode(_)
            | Self::Unreadable(_)
            | Self::Invalid(_)
            | Self::Unauthorized
            | Self::Encode(_)) => ApiError::detailed(other.status(), other.detail().unwrap_or_default()),
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("no route matches the path"),
            Self::MethodNotAllowed(allow) => write!(f, "method not allowed; allowed: {}", allow.join(", ")),
            Self::NotAcceptable(offered) => write!(f, "`Accept` matches none of: {}", offered.join(", ")),
            Self::PayloadTooLarge(limit) => write!(f, "request body exceeds {limit} bytes"),
            Self::UnsupportedMediaType(sent, declared) => {
                write!(f, "Content-Type `{sent}` is not one of: {declared}")
            }
            Self::Decode(why) | Self::Encode(why) => f.write_str(why),
            Self::Unreadable(why) => write!(f, "unreadable request body: {why}"),
            Self::Invalid(v) => write!(f, "{}: {}", v.instance_location, v.message),
            Self::Unauthorized => f.write_str("no security requirement is satisfied"),
            Self::Layer(e) | Self::Handler(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Rejection {}

/// A request that the server answers without your handler's response. The server's `error_response` renders it.
/// `Id` is the generated `Operation` of the API.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RejectedRequest<Id = ()> {
    /// Why.
    pub rejection: Rejection,
    /// The operation the request reached; `None` when no route matched.
    pub operation: Option<Id>,
    /// The error schema that the description declares for this operation and status when the generator can fill it.
    pub schema: Option<&'static ProblemSchema>,
    /// The JSON media types that the description declares for the error body of this operation and status. A body
    /// that your handler or a layer set goes out in one of them.
    pub media: &'static [&'static str],
    /// The `Accept` of the request, so that an error response may follow it. No other request header is here: a layer
    /// that refused the request consumed it, and a copy of every header for every request would cost each one. To tell
    /// which request failed, `error_response` runs inside the span of the request: take its trace ID.
    pub accept: Option<http::HeaderValue>,
}

impl<Id> RejectedRequest<Id> {
    /// Returns the response for a refused request. Its body is the first of these that applies:
    ///
    /// 1. The body of the [`ApiError`] that your handler or a layer returned.
    /// 2. The error body of the description, when the server can fill it by the names of its properties
    ///    ([`RejectedRequest::schema`]).
    /// 3. RFC 9457 `problem+json`.
    ///
    /// It is the default `error_response` of an `Api` whose error bodies the server can all fill.
    pub fn response(&self) -> Response {
        self.own_response().unwrap_or_else(|| {
            self.schema.map_or_else(|| self.rejection.problem().into_response(), |s| self.rejection.in_schema(s))
        })
    }

    /// Returns `body` as the JSON error body of the rejection, with its status and headers. A body that your handler or a
    /// layer returned in its [`ApiError`] goes out instead. A `body` that does not encode gives
    /// [`RejectedRequest::response`].
    pub fn json<T: serde::Serialize + ?Sized>(&self, body: &T) -> Response {
        if let Some(own) = self.own_response() {
            return own;
        }
        match serde_json::to_vec(body) {
            Ok(bytes) => {
                let mut r = self.rejection.response_head();
                r.set_body("application/json", bytes);
                r
            }
            Err(_) => self.response(),
        }
    }

    /// Returns `text` as the `text/plain` error body of the rejection, with its status and headers. A body that your
    /// handler or a layer returned in its [`ApiError`] goes out instead.
    pub fn text(&self, text: impl Into<String>) -> Response {
        if let Some(own) = self.own_response() {
            return own;
        }
        let mut r = self.rejection.response_head();
        r.set_body("text/plain; charset=utf-8", text.into());
        r
    }

    /// Returns the body that your handler or a layer set, in the JSON media type that the description declares for the
    /// operation and status: the one that `Accept` prefers, else the first, else `application/json`. `None` when the
    /// server made the error itself.
    #[must_use]
    pub fn own_response(&self) -> Option<Response> {
        let accept = self.accept.as_ref().and_then(|v| v.to_str().ok());
        let media =
            crate::media::negotiate(accept, self.media).and_then(|i| self.media.get(i)).or_else(|| self.media.first());
        self.rejection.own_response(media.copied().unwrap_or("application/json"))
    }

    /// Returns what went wrong: the detail of the rejection, or the reason phrase of its status.
    #[must_use]
    pub fn message(&self) -> String {
        self.rejection.detail().unwrap_or_else(|| reason_phrase(self.status().as_u16()).to_owned())
    }

    /// Returns the rejection as RFC 9457 problem details. Set `instance` or another member, then send it with
    /// [`Problem::into_response`].
    #[must_use]
    pub fn problem(&self) -> Problem {
        self.rejection.problem()
    }

    /// Returns the HTTP status.
    #[must_use]
    pub fn status(&self) -> http::StatusCode {
        self.rejection.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rejected request for `rejection` outside any operation.
    fn rejected(rejection: Rejection) -> RejectedRequest {
        RejectedRequest { rejection, operation: None, schema: None, media: &[], accept: None }
    }

    /// Returns the `error.type` that the reason phrase of `status` gives: `too_many_requests` for 429.
    fn phrase_name(status: u16) -> Option<String> {
        crate::status::reason(status).map(|phrase| phrase.to_lowercase().replace([' ', '-'], "_"))
    }

    /// Every rejection with the status, the `error.type` and the problem title that it gives. A rejection named after a
    /// status is named after its own. `covered` stops compiling when a variant is added.
    #[test]
    fn every_rejection_names_its_own_status() {
        use http::StatusCode as S;
        let layer = |status| Rejection::Layer(ApiError::detailed(status, "refused"));
        let unsupported = Rejection::UnsupportedMediaType("text/plain".into(), "application/json".into());
        let table = [
            (Rejection::NotFound, 404, "not_found"),
            (Rejection::MethodNotAllowed(vec!["GET"]), 405, "method_not_allowed"),
            (Rejection::NotAcceptable(vec!["application/json"]), 406, "not_acceptable"),
            (Rejection::PayloadTooLarge(10), 413, "payload_too_large"),
            (unsupported, 415, "unsupported_media_type"),
            (Rejection::Decode("no JSON".into()), 400, "bad_request"),
            (Rejection::Unreadable("timed out".into()), 400, "bad_request"),
            (Rejection::invalid("/query/limit", "is not a number"), 400, "invalid"),
            (Rejection::Unauthorized, 401, "unauthorized"),
            (layer(S::UNAUTHORIZED), 401, "unauthorized"),
            (layer(S::FORBIDDEN), 403, "forbidden"),
            (layer(S::TOO_MANY_REQUESTS), 429, "layer_error"),
            (layer(S::SERVICE_UNAVAILABLE), 503, "layer_error"),
            (Rejection::Handler(ApiError::detailed(S::NOT_FOUND, "no such order")), 404, "api_error"),
            (Rejection::Encode("no JSON".into()), 500, "encode_error"),
        ];
        let named_after_a_status = |name: &str| (100..600).any(|code| phrase_name(code).as_deref() == Some(name));
        for (rejection, status, name) in &table {
            covered(rejection);
            let shown = format!("{rejection:?}");
            assert_eq!(rejection.status().as_u16(), *status, "{shown}");
            assert_eq!(rejection.name(), *name, "{shown}");
            assert_eq!(rejection.problem().title, crate::status::reason(*status).unwrap_or_default(), "{shown}");
            if named_after_a_status(name) {
                assert_eq!(phrase_name(*status).as_deref(), Some(*name), "{shown}");
            }
        }
    }

    /// Lists every variant, so a new one fails to compile until the table has it.
    fn covered(rejection: &Rejection) {
        match rejection {
            Rejection::NotFound
            | Rejection::MethodNotAllowed(_)
            | Rejection::NotAcceptable(_)
            | Rejection::PayloadTooLarge(_)
            | Rejection::UnsupportedMediaType(..)
            | Rejection::Decode(_)
            | Rejection::Unreadable(_)
            | Rejection::Invalid(_)
            | Rejection::Unauthorized
            | Rejection::Layer(_)
            | Rejection::Handler(_)
            | Rejection::Encode(_) => {}
        }
    }

    /// A path that answers `OPTIONS` itself lists it once.
    #[test]
    fn allow_adds_options_once() {
        assert_eq!(allow_header(&["GET", "POST"]), "GET, POST, OPTIONS");
        assert_eq!(allow_header(&["OPTIONS", "GET"]), "OPTIONS, GET");
    }

    /// A body with no `Content-Type` passes. A declared one passes with parameters. Any other is refused with what
    /// the operation accepts.
    #[test]
    fn a_media_type_passes_when_declared_or_absent() {
        let declared = ["application/json", "text/plain"];
        assert_eq!(check_media("", &declared), Ok(()));
        assert_eq!(check_media("application/json; charset=utf-8", &declared), Ok(()));
        let refused =
            Rejection::UnsupportedMediaType("application/xml".to_owned(), "application/json, text/plain".to_owned());
        assert_eq!(check_media("application/xml", &declared), Err(refused));
    }

    /// A body past the limit is `413` with the limit. One that broke off is `400` with the cause.
    #[test]
    fn an_unread_body_is_too_large_or_unreadable() {
        use crate::source::BodyError;
        assert_eq!(Rejection::unread_body(BodyError::TooLarge, 8), Rejection::PayloadTooLarge(8));
        let broken = BodyError::Unreadable("reset".to_owned());
        assert_eq!(Rejection::unread_body(broken, 8), Rejection::Unreadable("reset".to_owned()));
    }

    /// A client error past decoding: a broken transport is unreadable, a size past the limit is `413`, and the rest is
    /// a body error with its text.
    #[test]
    fn a_client_error_maps_to_its_rejection() {
        assert_eq!(
            Rejection::from(ClientError::Transport("reset".to_owned())),
            Rejection::Unreadable("reset".to_owned())
        );
        assert_eq!(Rejection::from(ClientError::TooLarge(8)), Rejection::PayloadTooLarge(8));
        assert_eq!(
            Rejection::from(ClientError::Encode("no text".to_owned())),
            Rejection::Decode("cannot encode request: no text".to_owned())
        );
        let response = ClientError::Decode {
            status: Some(http::StatusCode::OK),
            message: "expected a number".to_owned(),
            body: bytes::Bytes::new(),
            pointer: String::new(),
        };
        assert!(matches!(Rejection::from(response), Rejection::Decode(_)), "a response that does not decode");
    }

    /// Each rejection says what went wrong in its own words.
    #[test]
    fn each_rejection_displays_its_cause() {
        let shown = [
            (Rejection::NotFound, "no route matches the path"),
            (Rejection::MethodNotAllowed(vec!["GET", "PUT"]), "method not allowed; allowed: GET, PUT"),
            (Rejection::NotAcceptable(vec!["application/json"]), "`Accept` matches none of: application/json"),
            (Rejection::PayloadTooLarge(8), "request body exceeds 8 bytes"),
            (
                Rejection::UnsupportedMediaType("text/csv".to_owned(), "application/json".to_owned()),
                "Content-Type `text/csv` is not one of: application/json",
            ),
            (Rejection::Decode("bad json".to_owned()), "bad json"),
            (Rejection::Encode("no text".to_owned()), "no text"),
            (Rejection::Unreadable("reset".to_owned()), "unreadable request body: reset"),
            (Rejection::Unauthorized, "no security requirement is satisfied"),
        ];
        for (rejection, text) in shown {
            assert_eq!(rejection.to_string(), text);
        }
    }

    #[test]
    fn a_const_field_gets_its_value() {
        let schema = ProblemSchema {
            media: "application/json",
            fields: &[
                ("detail", ProblemMember::Detail),
                ("object", ProblemMember::Const("\"error\"")),
                ("version", ProblemMember::Const("2")),
            ],
            open: false,
        };
        let r = Rejection::invalid("/query/limit", "is required").in_schema(&schema);
        let body: Value = serde_json::from_slice(r.body().bytes()).unwrap();
        assert_eq!(body, serde_json::json!({"detail": "/query/limit: is required", "object": "error", "version": 2}));
    }

    #[test]
    fn a_text_error_body_is_the_detail() {
        let schema = ProblemSchema { media: "text/plain", fields: &[], open: false };
        let r = Rejection::invalid("/query/limit", "is required").in_schema(&schema);
        assert_eq!(r.body().bytes(), b"/query/limit: is required");
        assert_eq!(r.headers().get("content-type").map(|v| v.to_str().unwrap()), Some("text/plain"));
    }

    /// A request body that the server fails to decode, as `json_decode(None, body)` reports it.
    fn undecoded(pointer: &str, message: &str) -> Rejection {
        Rejection::from(ClientError::Decode {
            status: None,
            message: message.to_owned(),
            body: bytes::Bytes::new(),
            pointer: pointer.to_owned(),
        })
    }

    #[test]
    fn a_body_that_does_not_decode_lists_one_violation() {
        let r = undecoded("/sku", "`ab` does not match `^[A-Z]{3}$`");
        assert_eq!(r.to_string(), "/body/sku: `ab` does not match `^[A-Z]{3}$`");
        let body: Value = serde_json::from_slice(r.problem().into_response().body().bytes()).unwrap();
        assert_eq!(
            body["errors"],
            serde_json::json!([{"detail": "`ab` does not match `^[A-Z]{3}$`", "pointer": "#/sku"}])
        );
    }

    #[test]
    fn a_missing_field_is_required_at_its_own_path() {
        let r = undecoded("", "missing field `name`");
        assert_eq!(r.to_string(), "/body/name: is required");
        let schema = ProblemSchema {
            media: "application/json",
            fields: &[("status", ProblemMember::Status), ("detail", ProblemMember::Detail)],
            open: true,
        };
        let body: Value = serde_json::from_slice(r.in_schema(&schema).body().bytes()).unwrap();
        assert_eq!(body["errors"], serde_json::json!([{"detail": "is required", "pointer": "#/name"}]));
        let nested = undecoded("/items/0", "missing field `id`");
        assert_eq!(nested.violations()[0].instance_location, "/body/items/0/id");
        let unknown = undecoded("", "unknown field `b`, expected `a`");
        assert_eq!(unknown.to_string(), "/body/b: is not allowed (additionalProperties)");
    }

    /// The field checks above depend on how `serde_json` words these errors.
    #[test]
    fn serde_words_a_missing_and_an_unknown_field_as_decode_violation_expects() {
        #[derive(Debug, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        #[expect(dead_code, reason = "only decoded")]
        struct Item {
            a: u8,
        }
        let rejection = |body: &[u8]| Rejection::from(crate::__private::json_decode::<Item>(None, body).unwrap_err());
        assert_eq!(rejection(b"{}").to_string(), "/body/a: is required");
        assert_eq!(rejection(br#"{"a":1,"b":2}"#).to_string(), "/body/b: is not allowed (additionalProperties)");
        let ClientError::Decode { message, .. } = crate::__private::json_decode::<u8>(None, b"-7").unwrap_err() else {
            panic!("a decode error")
        };
        assert_eq!(message, "invalid value: expected u8");
    }

    #[test]
    fn a_problem_takes_an_instance_and_keeps_its_headers() {
        let rejection = rejected(Rejection::MethodNotAllowed(vec!["GET"]));
        let mut problem = rejection.problem();
        problem.instance = Some("urn:request:7".to_owned());
        let r = problem.into_response();
        assert_eq!(r.headers().get("allow").map(|v| v.to_str().unwrap()), Some("GET, OPTIONS"));
        assert_eq!(r.headers().get("content-type").map(|v| v.to_str().unwrap()), Some("application/problem+json"));
        let body: Value = serde_json::from_slice(r.body().bytes()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"type": "about:blank", "title": "Method Not Allowed", "status": 405, "instance": "urn:request:7"})
        );
    }

    #[test]
    fn a_status_without_a_reason_phrase_is_titled_error() {
        let status = http::StatusCode::from_u16(599).unwrap();
        let problem = Rejection::Handler(ApiError::detailed(status, "upstream")).problem();
        assert_eq!(problem.title, "Error");
    }

    #[test]
    fn a_json_error_body_takes_the_status_and_headers_of_the_rejection() {
        let r = rejected(Rejection::MethodNotAllowed(vec!["GET"]));
        let resp = r.json(&serde_json::json!({"code": 405, "message": r.message()}));
        assert_eq!(resp.status(), 405);
        assert_eq!(resp.headers().get("allow").map(|v| v.to_str().unwrap()), Some("GET, OPTIONS"));
        let body: Value = serde_json::from_slice(resp.body().bytes()).unwrap();
        assert_eq!(body, serde_json::json!({"code": 405, "message": "Method Not Allowed"}));
        let own = problem_error(Problem::new(http::StatusCode::CONFLICT, "taken"));
        let resp = rejected(Rejection::Handler(own)).json(&serde_json::json!({"code": 409}));
        let body: Value = serde_json::from_slice(resp.body().bytes()).unwrap();
        assert_eq!(body["detail"], "taken", "the handler's own body goes out");
    }

    /// The handler's own body goes out in the JSON media type that the description declares for the status: the one
    /// that `Accept` prefers, else the first, else `application/json`.
    #[test]
    fn an_own_body_takes_the_declared_media_type() {
        let own = || Rejection::Handler(problem_error(Problem::new(http::StatusCode::CONFLICT, "out of stock")));
        let answer = |media: &'static [&'static str], accept: Option<&'static str>| {
            let accept = accept.map(http::HeaderValue::from_static);
            let r = RejectedRequest { media, accept, ..rejected(own()) }.response();
            r.headers().get("content-type").map(|v| v.to_str().unwrap().to_owned())
        };
        let both: &[&str] = &["application/problem+json", "application/json"];
        assert_eq!(answer(both, Some("application/json")).as_deref(), Some("application/json"));
        assert_eq!(answer(both, None).as_deref(), Some("application/problem+json"));
        assert_eq!(answer(&[], None).as_deref(), Some("application/json"));
    }

    /// `text` answers the detail as `text/plain`, with the status and headers of the rejection.
    #[test]
    fn a_text_error_body_takes_the_status_and_headers_of_the_rejection() {
        let rejection = rejected(Rejection::MethodNotAllowed(vec!["GET"]));
        let resp = rejection.text(rejection.message());
        assert_eq!(resp.status(), 405);
        assert_eq!(resp.headers().get("allow").map(|v| v.to_str().unwrap()), Some("GET, OPTIONS"));
        assert_eq!(resp.headers().get("content-type").map(|v| v.to_str().unwrap()), Some("text/plain; charset=utf-8"));
        assert_eq!(resp.body().bytes(), b"Method Not Allowed");
    }

    /// A request is refused at its first violation: the rejection carries that one, and the body lists it.
    #[test]
    fn an_invalid_request_holds_its_one_violation() {
        let rejection = Rejection::invalid("/query/limit", "must be at most 100");
        let Rejection::Invalid(Violation { instance_location, message, .. }) = &rejection else { panic!("invalid") };
        assert_eq!((instance_location.as_str(), message.as_str()), ("/query/limit", "must be at most 100"));
        assert_eq!(rejection.to_string(), "/query/limit: must be at most 100");
    }
}
