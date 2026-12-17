//! The features of the `honig` dependency: which generated half each serves and what turns it on.

/// Which generated half an adapter serves. The book says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// HTTP transports the client sends through.
    Client,
    /// Servers the generated router plugs into.
    Server,
    /// Logging both halves use.
    Both,
}

/// When the generated code needs a `honig` feature. Every feature is yours to list. `generate` stops when one that the
/// code needs is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// Needed: the crate generates the client or the server.
    Half(Side),
    /// Optional: an adapter for the library of the same name.
    Library(Side),
    /// Needed: a codec or a check. The description has a body, parameter or scheme that it parses. Or it has a format
    /// that it checks and that has no type of its own.
    Description,
    /// Optional: the types of string formats.
    Types,
    /// Optional.
    Chosen,
}

/// Every `honig` feature and when the generated code needs it.
///
/// The book's table of features shows this one.
pub(crate) const FEATURES: [(&str, Trigger); 20] = [
    (CLIENT, Trigger::Half(Side::Client)),
    (SERVER, Trigger::Half(Side::Server)),
    ("reqwest", Trigger::Library(Side::Client)),
    ("reqwest-middleware", Trigger::Library(Side::Client)),
    ("ureq", Trigger::Library(Side::Client)),
    ("gloo-net", Trigger::Library(Side::Client)),
    ("axum", Trigger::Library(Side::Server)),
    ("hyper", Trigger::Library(Side::Server)),
    ("tracing-opentelemetry", Trigger::Library(Side::Both)),
    (BASE64, Trigger::Description),
    (IDN, Trigger::Description),
    (JIFF, Trigger::Types),
    (UUID, Trigger::Types),
    (URL, Trigger::Types),
    (IPNET, Trigger::Types),
    (PKCE, Trigger::Description),
    (PATTERN, Trigger::Description),
    (XML, Trigger::Description),
    (WEBSOCKETS, Trigger::Description),
    ("simd", Trigger::Chosen),
];

/// The generated client's half of `honig`.
pub(crate) const CLIENT: &str = "client";
/// The generated server's half of `honig`.
pub(crate) const SERVER: &str = "server";
/// `email`, `idn-email`, `hostname` and `idn-hostname` checks (IDNA2008 and punycode).
pub(crate) const IDN: &str = "idn";
/// `ipv4-cidr` and `ipv6-cidr` as `ipnet` networks.
pub(crate) const IPNET: &str = "ipnet";
/// Dates and times as `jiff` types.
pub(crate) const JIFF: &str = "jiff";
/// Binary data in JSON, `http basic` credentials, `multipart/*` bodies and the `OAuth` 2.0 flows of the client: base64.
pub(crate) const BASE64: &str = "base64";
/// The OAuth 2.0 authorization code flow. The client starts it with a PKCE challenge.
pub(crate) const PKCE: &str = "pkce";
/// `pattern` and `patternProperties` checks.
pub(crate) const PATTERN: &str = "pattern";
/// `format: uri` as `url::Url`.
pub(crate) const URL: &str = "url";
/// `format: uuid` as `uuid::Uuid`.
pub(crate) const UUID: &str = "uuid";
/// XML bodies and parts.
pub(crate) const XML: &str = "xml";
/// The WebSocket channels of an AsyncAPI description.
pub(crate) const WEBSOCKETS: &str = "websockets";
