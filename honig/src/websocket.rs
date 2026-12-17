//! WebSocket (RFC 6455) over any HTTP version and any runtime.
//!
//! Code generated from an AsyncAPI description calls this module: the server answers a handshake to a channel's
//! address, and the client's `open_<channel>` returns a handle of the connection. Your code meets these items:
//!
//! | Item | Feature | When |
//! |---|---|---|
//! | [`HyperUpgrades`] | `hyper` | A server under hyper or axum: it hands the connection after `101` to the socket |
//! | [`CloseFrame`] and [`CloseCode`] | | A method of a channel returns one to close the connection |
//! | [`Reconnect`] | `client` | When a client's connection opens again after it dropped |
//! | [`Keepalive`] | | When a socket pings a quiet peer |
//!
//! A socket is two byte streams: the body of the request brings the peer's frames and the body of the response takes
//! this end's frames. That is what an extended `CONNECT` over HTTP/2 and HTTP/3 carries (RFC 8441, RFC 9220). A host
//! that hands the bytes over as an upgrade instead, as hyper does after `101 Switching Protocols` over HTTP/1.1 and
//! after `CONNECT` over HTTP/2, turns them into these two bodies: [`hyper_upgrades`] for hyper and axum.
//!
//! No runtime runs here: the response body drives the session as the server polls it.
//!
//! # What a socket does for you, and what it does not
//!
//! - It answers each ping with a pong and does the closing handshake. It pings a quiet peer by its [`Keepalive`],
//!   which ends the socket once the peer stays silent past the deadline: an upgraded connection whose peer vanished
//!   then ends too.
//! - A message longer than `max_message` bytes closes the socket with `1009`. A generated server and client pass their
//!   `max_body_bytes`.
//! - It negotiates no subprotocol and no extension: the answer to a handshake has no `Sec-WebSocket-Protocol` and no
//!   `Sec-WebSocket-Extensions`, so a message is never compressed.
//! - A frame that breaks RFC 6455 closes the socket with `1002`, and text that is not UTF-8 with `1007`.

use std::fmt;

mod correlation;
mod decoder;
mod frame;
pub(crate) mod handshake;
#[cfg(feature = "hyper")]
mod hyper;
#[cfg(feature = "client")]
mod session;
mod socket;
#[cfg(target_arch = "wasm32")]
mod wasm;

#[doc(hidden)]
#[doc(hidden)]
pub use correlation::{decode_correlated, decode_json, encode_correlated, encode_json};
#[cfg(feature = "server")]
#[doc(hidden)]
pub use handshake::{Accepted, accept_socket, serve};
#[doc(hidden)]
pub use handshake::{HandshakeError, Opening, RefusedError, accept_key, is_upgrade, open};
#[cfg(feature = "hyper")]
pub use hyper::{HyperUpgrades, HyperUpgradesLayer, Inbound, hyper_upgrades};
#[cfg(feature = "client")]
pub use session::Reconnect;
#[cfg(feature = "client")]
#[doc(hidden)]
pub use session::{Session, Signer};
pub use socket::{Keepalive, Sender, SocketError};
#[doc(hidden)]
pub use socket::{Message, Socket};

/// The status code of a close frame (RFC 6455 section 7.4): one that an endpoint may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CloseCode(u16);

impl CloseCode {
    /// `1000`: the purpose of the connection is fulfilled.
    pub const NORMAL: Self = Self(1000);
    /// `1001`: the endpoint goes away, such as a server going down.
    pub const GOING_AWAY: Self = Self(1001);
    /// `1002`: the peer broke the protocol.
    pub const PROTOCOL: Self = Self(1002);
    /// `1003`: a message of a type that the endpoint does not accept, such as binary where it accepts text.
    pub const UNSUPPORTED: Self = Self(1003);
    /// `1007`: a message that its type does not allow, such as text that is not UTF-8 or JSON that the channel does
    /// not declare.
    pub const INVALID_DATA: Self = Self(1007);
    /// `1008`: a message that the endpoint refuses by its policy.
    pub const POLICY: Self = Self(1008);
    /// `1009`: a message longer than the endpoint accepts.
    pub const TOO_BIG: Self = Self(1009);
    /// `1011`: the server met a condition that stopped it.
    pub const INTERNAL: Self = Self(1011);

    /// Returns the code `code`, or `None` when no endpoint may send it: `1004` to `1006`, `1015` and codes outside the
    /// ranges of section 7.4.2 never appear on the wire.
    #[must_use]
    pub fn new(code: u16) -> Option<Self> {
        Self::SENT.iter().any(|codes| codes.contains(&code)).then_some(Self(code))
    }

    /// Returns the code as a number.
    #[must_use]
    pub const fn as_u16(self) -> u16 {
        self.0
    }

    /// The codes of section 7.4.2 that may be sent: the protocol's, then those of libraries and applications.
    const SENT: [std::ops::RangeInclusive<u16>; 3] = [1000..=1003, 1007..=1014, 3000..=4999];
}

impl fmt::Display for CloseCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// What a close frame carries: its code and the reason, UTF-8 of at most 123 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseFrame {
    code: CloseCode,
    reason: String,
}

impl CloseFrame {
    /// The most bytes of a reason: a close frame carries 125 bytes, 2 of them its code (section 5.5).
    const MAX_REASON: usize = 123;

    /// Returns the frame that closes a connection with `code` and `reason`, the reason for people, possibly empty. A
    /// reason past 123 bytes is cut at the last character that fits.
    #[must_use]
    pub fn new(code: CloseCode, reason: impl Into<String>) -> Self {
        let mut reason = reason.into();
        let fits = reason.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|end| *end <= Self::MAX_REASON);
        reason.truncate(fits.last().unwrap_or(0));
        Self { code, reason }
    }

    /// Returns why the connection closes.
    #[must_use]
    pub const fn code(&self) -> CloseCode {
        self.code
    }

    /// Returns the reason for people, possibly empty.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// How a handler of a message closes the connection: with `frame`, after sending `reply` when there is one, as a
/// server that answers a refused login and then closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close<R> {
    /// The answer sent before the close frame.
    pub reply: Option<R>,
    /// The close frame.
    pub frame: CloseFrame,
}

impl<R> Close<R> {
    /// Returns the close that sends `reply`, then `frame`.
    #[must_use]
    pub const fn after(reply: R, frame: CloseFrame) -> Self {
        Self { reply: Some(reply), frame }
    }

    /// Returns the close with its reply encoded by `encode`. A reply that does not encode closes with the error of
    /// `encode` instead.
    #[doc(hidden)]
    pub fn encode(self, encode: impl FnOnce(R) -> Result<Message, CloseFrame>) -> Close<Message> {
        match self.reply.map(encode) {
            Some(Ok(reply)) => Close::after(reply, self.frame),
            Some(Err(frame)) => frame.into(),
            None => self.frame.into(),
        }
    }
}

impl<R> From<CloseFrame> for Close<R> {
    fn from(frame: CloseFrame) -> Self {
        Self { reply: None, frame }
    }
}

#[cfg(test)]
mod tests {
    use super::{CloseCode, CloseFrame};

    /// Section 7.4.2: `1005` and `1006` only report a close without a code, and `1015` a failed TLS handshake.
    #[test]
    fn a_code_that_no_endpoint_sends_is_none() {
        assert_eq!(CloseCode::new(1005), None);
        assert_eq!(CloseCode::new(2000), None);
        assert_eq!(CloseCode::new(4000).map(CloseCode::as_u16), Some(4000));
    }

    /// A close frame carries 125 bytes: the code and 123 bytes of reason, which ends at a whole character.
    #[test]
    fn a_long_reason_ends_at_the_last_character_that_fits() {
        let frame = CloseFrame::new(CloseCode::GOING_AWAY, "é".repeat(70));
        assert_eq!(frame.reason(), "é".repeat(61));
    }
}
