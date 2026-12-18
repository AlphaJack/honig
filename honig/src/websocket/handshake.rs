//! The opening handshake: an HTTP/1.1 upgrade (RFC 6455 section 4) or an extended `CONNECT` (RFC 8441, RFC 9220).

use std::fmt;

use http::{HeaderMap, HeaderValue, Method, StatusCode, Version, header};

/// The bytes of the nonce that `Sec-WebSocket-Key` carries in base64 (section 4.1).
const NONCE: usize = 16;

/// The value that RFC 6455 section 1.3 appends to the client's key.
const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Returns `Sec-WebSocket-Accept` for the client's `Sec-WebSocket-Key`: the base64 SHA-1 of the key and the GUID.
pub fn accept_key(key: &[u8]) -> String {
    let mut sha1 = sha1_smol::Sha1::new();
    sha1.update(key);
    sha1.update(GUID);
    crate::base64::base64(&sha1.digest().bytes())
}

/// Why a request does not open a WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeError {
    /// Neither an HTTP/1.1 `GET` with `Upgrade: websocket` nor an extended `CONNECT` over HTTP/2 or HTTP/3.
    NotWebSocket,
    /// `Sec-WebSocket-Version` is missing or not `13`. The answer is `426` with the version that this end speaks.
    Version,
    /// `Sec-WebSocket-Key` is missing or not 16 bytes in base64.
    Key,
    /// No `HyperUpgrades` takes the bytes that hyper hands over after the upgrade.
    Upgrades,
}

impl HandshakeError {
    /// Returns the answer to the request: `426 Upgrade Required` with `Sec-WebSocket-Version: 13` for a version, `500
    /// Internal Server Error` for [`HandshakeError::Upgrades`], `400 Bad Request` otherwise.
    pub fn response(&self) -> crate::Response {
        let mut resp = http::Response::new(crate::Body::new(self.to_string()));
        *resp.status_mut() = match self {
            Self::Version => {
                resp.headers_mut().insert(header::SEC_WEBSOCKET_VERSION, HeaderValue::from_static("13"));
                StatusCode::UPGRADE_REQUIRED
            }
            Self::Upgrades => StatusCode::INTERNAL_SERVER_ERROR,
            Self::NotWebSocket | Self::Key => StatusCode::BAD_REQUEST,
        };
        resp
    }
}

impl fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotWebSocket => "the request does not open a WebSocket",
            Self::Version => "Sec-WebSocket-Version is not 13",
            Self::Key => "Sec-WebSocket-Key is not 16 bytes in base64",
            Self::Upgrades => "the server takes no bytes after the upgrade: wrap its service in HyperUpgrades",
        })
    }
}

impl std::error::Error for HandshakeError {}

/// Does any comma-separated token of the header `name` equal `token`, ignoring case?
fn has_token(headers: &HeaderMap, name: header::HeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
}

/// Is `req` an extended `CONNECT` for a WebSocket (RFC 8441 section 4)?
fn is_extended_connect<B>(req: &http::Request<B>) -> bool {
    extended_connect(req.method(), req.version(), req.uri(), req.extensions())
}

/// Is the request of this method, version, URI and extensions an extended `CONNECT` for a WebSocket? A plain `CONNECT`
/// names only an authority: no path. Under hyper its `:protocol` must be `websocket`.
fn extended_connect(method: &Method, version: Version, uri: &http::Uri, extensions: &http::Extensions) -> bool {
    method == Method::CONNECT
        && matches!(version, Version::HTTP_2 | Version::HTTP_3)
        && uri.path_and_query().is_some()
        && names_websocket(extensions)
}

/// Does the `:protocol` that hyper put in `extensions` name `websocket`? A request without one has no other protocol.
#[cfg(feature = "hyper")]
fn names_websocket(extensions: &http::Extensions) -> bool {
    extensions.get::<hyper::ext::Protocol>().is_none_or(|p| p.as_str().eq_ignore_ascii_case("websocket"))
}

/// Returns `true`: without the `hyper` feature no host puts its `:protocol` where this crate reads it.
#[cfg(not(feature = "hyper"))]
const fn names_websocket(_: &http::Extensions) -> bool {
    true
}

/// Does `req` ask for a WebSocket: an HTTP/1.1 `GET` with `Upgrade: websocket`, or an extended `CONNECT`?
pub fn is_upgrade<B>(req: &http::Request<B>) -> bool {
    is_extended_connect(req) || (req.method() == Method::GET && has_token(req.headers(), header::UPGRADE, "websocket"))
}

/// [`is_upgrade`] of a request's head.
#[cfg(feature = "server")]
pub(crate) fn head_is_upgrade(head: &http::request::Parts) -> bool {
    extended_connect(&head.method, head.version, &head.uri, &head.extensions)
        || (head.method == Method::GET && has_token(&head.headers, header::UPGRADE, "websocket"))
}

/// Returns whether the body of `head` brings the client's frames: it is a handshake, and no host such as
/// [`hyper_upgrades`](super::hyper_upgrades) put the bytes after the upgrade beside the body. Under such a host the body
/// is the HTTP body of the handshake, which the limits of the server bound.
#[cfg(feature = "server")]
pub(crate) fn body_is_frames(head: &http::request::Parts) -> bool {
    head_is_upgrade(head) && !upgraded_beside(&head.extensions)
}

/// Returns whether [`hyper_upgrades`](super::hyper_upgrades) put the bytes after the upgrade beside the body.
#[cfg(feature = "hyper")]
fn upgraded_beside(extensions: &http::Extensions) -> bool {
    extensions.get::<super::socket::AfterUpgrade>().is_some()
}

/// Returns `false`: without the `hyper` feature no host puts the bytes after an upgrade beside the body.
#[cfg(all(feature = "server", not(feature = "hyper")))]
const fn upgraded_beside(_: &http::Extensions) -> bool {
    false
}

/// Returns the head of the answer that accepts `req`: `101` with `Sec-WebSocket-Accept` over HTTP/1.1, `200` after
/// an extended `CONNECT`.
#[cfg(feature = "server")]
pub(crate) fn accept<B>(req: &http::Request<B>) -> Result<http::response::Builder, HandshakeError> {
    let headers = req.headers();
    if is_extended_connect(req) {
        check_version(headers)?;
        return Ok(http::Response::builder().status(StatusCode::OK));
    }
    let upgrade = req.method() == Method::GET
        && req.version() >= Version::HTTP_11
        && has_token(headers, header::CONNECTION, "upgrade")
        && has_token(headers, header::UPGRADE, "websocket");
    if !upgrade {
        return Err(HandshakeError::NotWebSocket);
    }
    check_version(headers)?;
    let key = headers.get(header::SEC_WEBSOCKET_KEY).ok_or(HandshakeError::Key)?;
    let decoded = key.to_str().ok().and_then(crate::base64::unbase64);
    if decoded.is_none_or(|k| k.len() != NONCE) {
        return Err(HandshakeError::Key);
    }
    Ok(http::Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "Upgrade")
        .header(header::SEC_WEBSOCKET_ACCEPT, accept_key(key.as_bytes())))
}

/// Returns whether the web page that sent `head` may open a WebSocket: it has no `Origin` (it comes from no browser), or
/// its `Origin` is the server's own (RFC 6454 section 4): the host and port that the request names, a default port left
/// out on either side, and the scheme of the request where it names one, as HTTP/2 does. A browser sends its cookies with a handshake from any site,
/// and neither CORS nor a CSRF header protects one (RFC 6455 section 10.2).
#[cfg(feature = "server")]
pub(crate) fn origin_allowed(head: &http::request::Parts) -> bool {
    let mut origins = head.headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next() else { return true };
    if origins.next().is_some() {
        return false;
    }
    let Ok(origin) = origin.to_str() else { return false };
    let named = head.uri.authority().map(http::uri::Authority::as_str).or_else(|| {
        let host = head.headers.get(header::HOST)?;
        host.to_str().ok()
    });
    let (Some((scheme, authority)), Some(named)) = (origin.split_once("://"), named) else { return false };
    let (default, secure) = match scheme.to_ascii_lowercase().as_str() {
        "http" => (":80", false),
        "https" => (":443", true),
        _ => return false,
    };
    let served = head.uri.scheme_str().map(|s| matches!(s.to_ascii_lowercase().as_str(), "https" | "wss"));
    let bare = |a: &str| a.strip_suffix(default).unwrap_or(a).to_ascii_lowercase();
    served.is_none_or(|served| served == secure) && bare(authority) == bare(named)
}

#[cfg(feature = "server")]
fn check_version(headers: &HeaderMap) -> Result<(), HandshakeError> {
    match headers.get(header::SEC_WEBSOCKET_VERSION) {
        Some(v) if v == "13" => Ok(()),
        Some(_) | None => Err(HandshakeError::Version),
    }
}

/// Accepts `req` and returns the answer whose body runs `session` on the socket.
///
/// The client's frames are the bytes after `101` that a host such as [`hyper_upgrades`](super::hyper_upgrades) adds to
/// `req`, else its body. A message longer than `max_message` bytes closes the socket with `1009`.
///
/// # Errors
/// The request does not open a WebSocket. [`HandshakeError::response`] is the answer to send.
#[cfg(feature = "server")]
pub fn serve<B, F, Fut>(
    req: http::Request<B>,
    max_message: usize,
    session: F,
) -> Result<crate::Response, HandshakeError>
where
    B: http_body::Body<Data = bytes::Bytes> + Send + Unpin + 'static,
    B::Error: fmt::Display,
    F: FnOnce(super::Socket) -> Fut,
    Fut: Future<Output = ()> + crate::transport::MaybeSend + 'static,
{
    let head = accept(&req)?;
    let (mut parts, body) = req.into_parts();
    let inbound = match after_upgrade(&mut parts.extensions)? {
        Some(bytes) => bytes,
        None => crate::request_body::unread(body, &parts.headers, usize::MAX, None),
    };
    let body = super::socket::session(inbound, super::socket::queue(), max_message, session);
    head.body(body).map_err(|_invalid_head| HandshakeError::NotWebSocket)
}

/// A handshake that a generated channel checked: the answer that opens the WebSocket and the frames the client sends.
#[cfg(feature = "server")]
#[doc(hidden)]
#[derive(Debug)]
pub struct Accepted {
    head: http::response::Builder,
    inbound: crate::ByteStream,
    out: super::socket::Writer,
    frames: super::socket::Reader,
}

/// Returns the handshake `req` checked, its frames taken out of its body: the rest of `req` goes to the handshake
/// method. A request that opens no WebSocket gets the answer of its [`HandshakeError`].
///
/// # Errors
/// The answer to a request that opens no WebSocket.
#[cfg(feature = "server")]
#[doc(hidden)]
pub fn accept_socket(req: &mut crate::Request) -> Result<Accepted, crate::Response> {
    let head = accept(req).map_err(|e| e.response())?;
    let (out, frames) = super::socket::queue();
    let inbound = match after_upgrade(req.extensions_mut()).map_err(|e| e.response())? {
        Some(bytes) => bytes,
        None => std::mem::take(req.body_mut()).into_stream(),
    };
    Ok(Accepted { head, inbound, out, frames })
}

/// Takes the bytes after the upgrade that [`hyper_upgrades`](super::hyper_upgrades) put beside the body.
///
/// # Errors
/// hyper hands over those bytes, and no [`hyper_upgrades`](super::hyper_upgrades) took them.
#[cfg(feature = "hyper")]
fn after_upgrade(extensions: &mut http::Extensions) -> Result<Option<crate::ByteStream>, HandshakeError> {
    if let Some(super::socket::AfterUpgrade(bytes)) = extensions.remove() {
        return Ok(Some(bytes));
    }
    if extensions.get::<hyper::upgrade::OnUpgrade>().is_some() {
        return Err(HandshakeError::Upgrades);
    }
    Ok(None)
}

/// Returns `None`: without the `hyper` feature no host puts the bytes after an upgrade beside the body.
#[cfg(all(feature = "server", not(feature = "hyper")))]
const fn after_upgrade(_: &mut http::Extensions) -> Result<Option<crate::ByteStream>, HandshakeError> {
    Ok(None)
}

#[cfg(feature = "server")]
impl Accepted {
    /// Returns what sends to the client: a message sent before the socket opens waits for it.
    #[must_use]
    pub fn sender(&self) -> super::Sender {
        super::Sender::new(self.out.clone(), false)
    }

    /// Returns the answer that opens the WebSocket: its body runs `session` on the socket, in a `websocket` span
    /// that follows from the span of the request. The span outlives the request, which closes as the socket opens.
    /// Each pattern match of `session` takes at most the `max_pattern_time` in force here, that of the server. The
    /// socket pings a quiet client by `keepalive`.
    #[must_use]
    pub fn open<F, Fut>(self, max_message: usize, keepalive: super::Keepalive, session: F) -> crate::Response
    where
        F: FnOnce(super::Socket) -> Fut,
        Fut: Future<Output = ()> + crate::transport::MaybeSend + 'static,
    {
        let limit = crate::pattern_time::limit();
        let span = tracing::info_span!("websocket", "otel.name" = "websocket");
        span.follows_from(tracing::Span::current());
        let session = move |mut socket: super::Socket| {
            socket.set_keepalive(keepalive);
            tracing::Instrument::instrument(crate::pattern_time::limited(limit, session(socket)), span)
        };
        let body = super::socket::session(self.inbound, (self.out, self.frames), max_message, session);
        self.head.body(body).unwrap_or_else(|_invalid_head| HandshakeError::NotWebSocket.response())
    }
}

/// The client's half of a handshake in progress: what checks the answer and then becomes the socket.
#[derive(Debug)]
pub struct Opening {
    /// The `Sec-WebSocket-Key` sent over HTTP/1.1. `None` after an extended `CONNECT`.
    key: Option<String>,
    out: super::socket::Writer,
    /// The frames that the socket sends, until [`Opening::frames`] or [`Opening::finish`] takes them.
    frames: Option<super::socket::Reader>,
}

/// Returns the request that opens a WebSocket to `uri` over `version`, and what finishes it once the answer comes.
///
/// Over HTTP/1.1 the request is a `GET` with `Upgrade: websocket`. Over HTTP/2 and HTTP/3 it is an extended `CONNECT`:
/// the transport adds the `:protocol` pseudo-header `websocket` (hyper's and h3's `ext::Protocol`). The request has no
/// body. A transport that sends the frames as the request body takes them with [`Opening::frames`] first. Otherwise
/// [`Opening::finish`] returns them to write to the upgraded connection.
///
/// # Errors
/// No randomness for the key.
pub fn open(uri: http::Uri, version: Version) -> Result<(crate::Request, Opening), super::SocketError> {
    let (out, frames) = super::socket::queue();
    let mut req = http::Request::new(crate::Body::default());
    *req.uri_mut() = uri;
    *req.version_mut() = version;
    let headers = req.headers_mut();
    headers.insert(header::SEC_WEBSOCKET_VERSION, HeaderValue::from_static("13"));
    if version >= Version::HTTP_2 {
        *req.method_mut() = Method::CONNECT;
        return Ok((req, Opening { key: None, out, frames: Some(frames) }));
    }
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|e| super::SocketError::Transport(e.to_string()))?;
    let key = crate::base64::base64(&nonce);
    let value = HeaderValue::from_str(&key).map_err(|e| super::SocketError::Transport(e.to_string()))?;
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::SEC_WEBSOCKET_KEY, value);
    Ok((req, Opening { key: Some(key), out, frames: Some(frames) }))
}

/// Why an answer does not open the WebSocket that a client asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusedError {
    /// The server answered with this status: not `101` over HTTP/1.1, not `2xx` after an extended `CONNECT`.
    Status(StatusCode),
    /// `Sec-WebSocket-Accept` is missing or does not match the key.
    Accept,
}

impl fmt::Display for RefusedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(status) => write!(f, "the server answered {status} and not a WebSocket"),
            Self::Accept => f.write_str("Sec-WebSocket-Accept does not match the key"),
        }
    }
}

impl std::error::Error for RefusedError {}

impl Opening {
    /// Takes the frames that the socket will send, as the body of the request: for a transport that streams the
    /// request body of an extended `CONNECT`, such as HTTP/3. `None` once taken.
    pub fn frames(&mut self) -> Option<crate::Body> {
        self.frames.take().map(|f| crate::Body::stream(crate::ByteStream::new(f)))
    }

    /// Checks the head of the answer and returns the socket that reads `inbound`: the response body, or the bytes of
    /// the upgraded connection. The second value is the body of frames to write to that connection, unless
    /// [`Opening::frames`] took them.
    ///
    /// A message longer than `max_message` bytes closes the socket with `1009`.
    ///
    /// # Errors
    /// The server did not accept the WebSocket.
    pub fn finish(
        mut self,
        head: &http::response::Parts,
        inbound: crate::ByteStream,
        max_message: usize,
    ) -> Result<(super::Socket, Option<crate::Body>), RefusedError> {
        let frames = self.frames();
        let Self { key, out, .. } = self;
        match key {
            None if !head.status.is_success() => return Err(RefusedError::Status(head.status)),
            None => {}
            Some(_) if head.status != StatusCode::SWITCHING_PROTOCOLS => return Err(RefusedError::Status(head.status)),
            Some(key) => {
                let accept = head.headers.get(header::SEC_WEBSOCKET_ACCEPT);
                if accept.is_none_or(|a| a.as_bytes() != accept_key(key.as_bytes()).as_bytes()) {
                    return Err(RefusedError::Accept);
                }
            }
        }
        Ok((super::socket::socket(inbound, out, super::decoder::Role::Client, max_message), frames))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handshake from a page of the server's own site, or from no browser, opens; one from another site does not.
    #[cfg(feature = "server")]
    #[test]
    fn a_handshake_opens_only_from_its_own_site() {
        let head = |origins: &[&str]| {
            let mut req = http::Request::get("/alerts").header(header::HOST, "Shop.example.com");
            for origin in origins {
                req = req.header(header::ORIGIN, *origin);
            }
            req.body(()).unwrap().into_parts().0
        };
        for (origins, opens) in [
            (&[][..], true),
            (&["https://shop.example.com"][..], true),
            (&["http://shop.example.com:80"][..], true),
            (&["https://shop.example.com:443"][..], true),
            (&["https://admin.example.com"][..], false),
            (&["https://shop.example.com:8443"][..], false),
            (&["https://evil.example"][..], false),
            (&["null"][..], false),
            (&["https://shop.example.com", "https://evil.example"][..], false),
        ] {
            assert_eq!(origin_allowed(&head(origins)), opens, "{origins:?}");
        }
        let h2 = http::Request::get("https://shop.example.com/alerts")
            .header(header::ORIGIN, "https://shop.example.com")
            .body(())
            .unwrap()
            .into_parts()
            .0;
        assert!(origin_allowed(&h2), "the authority of an HTTP/2 request names the server");
    }

    /// A page served over plain HTTP opens no WebSocket on the same host over TLS: a network attacker could write it.
    #[cfg(feature = "server")]
    #[test]
    fn a_handshake_opens_only_from_a_page_of_its_scheme() {
        let head = |uri: &str, origin: &str| {
            http::Request::get(uri).header(header::ORIGIN, origin).body(()).unwrap().into_parts().0
        };
        for (uri, origin, opens) in [
            ("https://shop.example.com/alerts", "http://shop.example.com", false),
            ("https://shop.example.com/alerts", "http://shop.example.com:443", false),
            ("http://shop.example.com/alerts", "https://shop.example.com:80", false),
            ("wss://shop.example.com/alerts", "https://shop.example.com", true),
            ("ws://shop.example.com/alerts", "http://shop.example.com", true),
        ] {
            assert_eq!(origin_allowed(&head(uri, origin)), opens, "{uri} from {origin}");
        }
    }

    #[test]
    fn the_accept_key_of_rfc_6455_section_1_3() {
        assert_eq!(accept_key(b"dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    #[cfg(feature = "server")]
    fn an_upgrade_without_version_13_asks_for_it() {
        let req = http::Request::get("/live")
            .header(header::CONNECTION, "keep-alive, Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "8")
            .body(())
            .unwrap();
        let err = accept(&req).unwrap_err();
        let resp = err.response();
        assert_eq!(resp.status(), StatusCode::UPGRADE_REQUIRED);
        assert_eq!(resp.headers()[header::SEC_WEBSOCKET_VERSION], "13");
    }

    #[test]
    #[cfg(feature = "server")]
    fn an_extended_connect_over_http_2_is_accepted_with_200() {
        let req = http::Request::connect("https://shop.example/live")
            .version(Version::HTTP_2)
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .body(())
            .unwrap();
        assert!(is_upgrade(&req));
        assert_eq!(accept(&req).unwrap().body(()).unwrap().status(), StatusCode::OK);
    }

    /// An HTTP/1.1 upgrade opens only as a `GET` that asks for `Connection: Upgrade` and `Upgrade: websocket`.
    #[test]
    #[cfg(feature = "server")]
    fn an_upgrade_needs_a_get_with_both_upgrade_headers() {
        let upgrade = |method: Method, connection: Option<&str>, upgrade: Option<&str>| {
            let mut req = http::Request::builder()
                .method(method)
                .uri("/stock")
                .header(header::SEC_WEBSOCKET_VERSION, "13")
                .header(header::SEC_WEBSOCKET_KEY, "dGhlIHNhbXBsZSBub25jZQ==");
            if let Some(connection) = connection {
                req = req.header(header::CONNECTION, connection);
            }
            if let Some(upgrade) = upgrade {
                req = req.header(header::UPGRADE, upgrade);
            }
            accept(&req.body(()).unwrap()).map(|head| head.body(()).unwrap().status())
        };
        assert_eq!(upgrade(Method::GET, Some("Upgrade"), Some("websocket")), Ok(StatusCode::SWITCHING_PROTOCOLS));
        for (method, connection, websocket) in [
            (Method::POST, Some("Upgrade"), Some("websocket")),
            (Method::GET, None, Some("websocket")),
            (Method::GET, Some("Upgrade"), None),
        ] {
            assert_eq!(upgrade(method, connection, websocket), Err(HandshakeError::NotWebSocket));
        }
    }

    /// The body of a handshake brings the client's frames, unless hyper put them beside it. The body of any other
    /// request is an HTTP body.
    #[test]
    #[cfg(feature = "server")]
    fn only_the_body_of_a_handshake_brings_frames() {
        let head = |method: Method, upgrade: Option<&str>| {
            let mut req = http::Request::builder().method(method).uri("/stock");
            if let Some(upgrade) = upgrade {
                req = req.header(header::UPGRADE, upgrade);
            }
            req.body(()).unwrap().into_parts().0
        };
        assert!(body_is_frames(&head(Method::GET, Some("websocket"))));
        assert!(!body_is_frames(&head(Method::POST, Some("websocket"))));
        assert!(!body_is_frames(&head(Method::GET, None)));
        assert!(!body_is_frames(&head(Method::GET, Some("h2c"))));
        let connect = http::Request::connect("https://shop.example/stock").version(Version::HTTP_2).body(()).unwrap();
        assert!(body_is_frames(&connect.into_parts().0));
    }

    /// Under hyper the frames of a handshake come beside its body, which stays the HTTP body of the request.
    #[test]
    #[cfg(feature = "hyper")]
    fn the_body_of_a_handshake_under_hyper_brings_no_frames() {
        let mut head =
            http::Request::get("/stock").header(header::UPGRADE, "websocket").body(()).unwrap().into_parts().0;
        head.extensions.insert(super::super::socket::AfterUpgrade(crate::Body::default().into_stream()));
        assert!(!body_is_frames(&head));
    }

    /// A client over HTTP/2 opens its socket on any `2xx` answer to its extended `CONNECT`, and refuses any other.
    #[test]
    fn an_extended_connect_opens_on_a_2xx_answer() {
        let finish = |status: StatusCode| {
            let (_, opening) = open("https://shop.example/stock".parse().unwrap(), Version::HTTP_2).unwrap();
            let head = http::Response::builder().status(status).body(()).unwrap().into_parts().0;
            opening.finish(&head, crate::Body::default().into_stream(), 1024).map(|_| ())
        };
        assert_eq!(finish(StatusCode::OK), Ok(()));
        let refused = finish(StatusCode::NOT_FOUND).unwrap_err();
        assert_eq!(refused, RefusedError::Status(StatusCode::NOT_FOUND));
        assert_eq!(refused.to_string(), "the server answered 404 Not Found and not a WebSocket");
        assert_eq!(RefusedError::Accept.to_string(), "Sec-WebSocket-Accept does not match the key");
    }

    /// Under hyper an extended `CONNECT` for another protocol, such as `connect-udp`, opens no WebSocket.
    #[test]
    #[cfg(feature = "hyper")]
    fn an_extended_connect_for_another_protocol_is_no_upgrade() {
        let connect = |protocol| {
            let mut req =
                http::Request::connect("https://shop.example/live").version(Version::HTTP_2).body(()).unwrap();
            req.extensions_mut().insert(hyper::ext::Protocol::from_static(protocol));
            req
        };
        assert!(is_upgrade(&connect("websocket")));
        assert!(!is_upgrade(&connect("connect-udp")));
    }

    /// Records each event of the thread that made it as `span: message code`, the span being the one entered or `-`.
    /// It is the global subscriber: a call site that another test meets first, with no subscriber of its own, then
    /// stays enabled.
    #[cfg(feature = "server")]
    #[derive(Clone)]
    struct Events {
        thread: std::thread::ThreadId,
        spans: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>,
        entered: std::sync::Arc<std::sync::Mutex<Vec<u64>>>,
        lines: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[cfg(feature = "server")]
    impl Events {
        fn new() -> Self {
            Self {
                thread: std::thread::current().id(),
                spans: std::sync::Arc::default(),
                entered: std::sync::Arc::default(),
                lines: std::sync::Arc::default(),
            }
        }

        /// Whether the calling thread is the one that it records.
        fn here(&self) -> bool {
            std::thread::current().id() == self.thread
        }
    }

    #[cfg(feature = "server")]
    impl tracing::Subscriber for Events {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            if !self.here() {
                return tracing::span::Id::from_u64(u64::MAX);
            }
            let mut spans = locked(&self.spans);
            spans.push(span.metadata().name());
            tracing::span::Id::from_u64(u64::try_from(spans.len()).unwrap_or(u64::MAX))
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Fields(String, String);
            impl tracing::field::Visit for Fields {
                fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
                    match field.name() {
                        "message" => self.0 = format!("{value:?}"),
                        "websocket.close.code" => self.1 = format!("{value:?}"),
                        _ => {}
                    }
                }
            }
            if !self.here() {
                return;
            }
            let mut fields = Fields(String::new(), String::new());
            event.record(&mut fields);
            let entered = locked(&self.entered).last().and_then(|id| usize::try_from(*id).ok());
            let span = entered.and_then(|id| locked(&self.spans).get(id - 1).copied()).unwrap_or("-");
            locked(&self.lines).push(format!("{span}: {} {}", fields.0, fields.1));
        }
        fn enter(&self, span: &tracing::span::Id) {
            if self.here() {
                locked(&self.entered).push(span.into_u64());
            }
        }
        fn exit(&self, _: &tracing::span::Id) {
            if self.here() {
                locked(&self.entered).pop();
            }
        }
    }

    /// Returns what `mutex` guards, also after a panic of a test that held it.
    #[cfg(feature = "server")]
    fn locked<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A message past the limit of the server is recorded in the span of its socket: the violation, then the close
    /// that answers it. The client records the close it got.
    #[cfg(feature = "server")]
    #[test]
    fn what_happens_on_a_socket_is_recorded_in_its_span() {
        const LIMIT: usize = 16;
        const CLIENT_LIMIT: usize = 1 << 16;
        let events = Events::new();
        tracing::subscriber::set_global_default(events.clone()).unwrap();
        crate::block_on(async {
            let server = tower::service_fn(|mut req: crate::Request| async move {
                let accepted = match accept_socket(&mut req) {
                    Ok(accepted) => accepted,
                    Err(refused) => return Ok::<_, std::convert::Infallible>(refused),
                };
                Ok(accepted.open(LIMIT, crate::websocket::Keepalive::never(), |mut socket| async move {
                    while socket.recv().await.is_some() {}
                }))
            });
            let (mut req, mut opening) =
                open("http://shop.example.com/stock".parse().unwrap(), Version::HTTP_11).unwrap();
            *req.body_mut() = opening.frames().unwrap();
            let (head, body) = tower::ServiceExt::oneshot(server, req).await.unwrap().into_parts();
            let mut socket = opening.finish(&head, body.into_stream(), CLIENT_LIMIT).unwrap().0;
            socket.send(super::super::Message::Text("restocked".repeat(LIMIT))).await.unwrap();
            while socket.recv().await.is_some() {}
        });
        let lines = events.lines.lock().unwrap().clone();
        assert_eq!(
            lines,
            [
                "websocket: the peer broke the WebSocket protocol 1009",
                "websocket: this end closes the WebSocket 1009",
                "-: the peer closed the WebSocket 1009",
            ]
        );
    }
}
