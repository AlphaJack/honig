//! WebSocket (RFC 6455) over any HTTP version and any runtime.
//!
//! Code generated from an AsyncAPI description calls this module: the server answers a handshake to a channel's
//! address, and the client's `open_<channel>` returns a handle over a [`Session`]. Your code meets these items:
//!
//! | Item | Feature | When |
//! |---|---|---|
//! | [`HyperUpgrades`] | `hyper` | A server under hyper or axum: it hands the connection after `101` to the socket |
//! | [`CloseFrame`] and [`CloseCode`] | | A method of a channel returns one to close the connection |
//! | [`Reconnect`] | `client` | When a client's connection opens again after it dropped |
//! | [`Socket`], [`serve`] and [`open`] | `server` for [`serve`] | A WebSocket without a description |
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
//! - It answers each ping with a pong and does the closing handshake. It sends no ping of its own: a peer that
//!   vanishes without closing the connection is noticed only by the timeouts of your server or transport.
//! - A message longer than `max_message` bytes closes the socket with `1009`. A generated server and client pass their
//!   `max_body_bytes`.
//! - It negotiates no subprotocol and no extension: the answer to a handshake has no `Sec-WebSocket-Protocol` and no
//!   `Sec-WebSocket-Extensions`, so a message is never compressed.
//! - A frame that breaks RFC 6455 closes the socket with `1002`, and text that is not UTF-8 with `1007`.

use std::fmt;

mod address;
mod correlation;
mod decoder;
mod frame;
pub(crate) mod handshake;
#[cfg(feature = "hyper")]
mod hyper;
#[cfg(feature = "client")]
mod session;
mod socket;

#[doc(hidden)]
pub use address::fill;
#[doc(hidden)]
pub use correlation::{decode_correlated, decode_json, encode_correlated, encode_json};
pub use handshake::{HandshakeError, Opening, RefusedError, accept_key, is_upgrade, open};
#[cfg(feature = "server")]
pub use handshake::{open_socket, refused_socket, serve};
#[cfg(feature = "hyper")]
pub use hyper::{Connection, HyperUpgrades, HyperUpgradesLayer, Inbound, Upgrade, hyper_upgrades, upgraded};
#[cfg(feature = "client")]
pub use session::{Reconnect, Session, Signer};
pub use socket::{Message, Sender, Socket, SocketError};

/// The status code of a close frame (RFC 6455 section 7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CloseCode(pub u16);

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

    /// May an endpoint send this code in a close frame? `1004` to `1006`, `1015` and codes outside the ranges of
    /// section 7.4.2 never appear on the wire.
    pub fn may_be_sent(self) -> bool {
        Self::SENT.iter().any(|codes| codes.contains(&self.0))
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
    /// Why the connection closes.
    pub code: CloseCode,
    /// The reason for people, possibly empty.
    pub reason: String,
}
