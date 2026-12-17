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

pub use crate::close::{CloseCode, CloseFrame};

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
