//! WebSocket (RFC 6455) over any HTTP version and any runtime.
//!
//! Code generated from an AsyncAPI description calls this module: the server answers a handshake to a channel's
//! address, and the client's `open_<channel>` returns a handle of the connection. Your code meets these items:
//!
//! | Item | Feature | When |
//! |---|---|---|
//! | [`hyper::Handoff`] | `hyper` | A server under hyper or axum: it hands the connection after `101` to the socket |
//! | [`CloseFrame`] and [`CloseCode`] | | A method of a channel returns one to close the connection |
//! | [`Senders`] | | To push to a connection by a key of yours, such as the account that opened it |
//! | [`Keepalive`] | | When a socket pings a quiet peer |
//!
//! A socket is two byte streams: the body of the request brings the peer's frames and the body of the response takes
//! this end's frames. That is what an extended `CONNECT` over HTTP/2 and HTTP/3 carries (RFC 8441, RFC 9220). A host
//! that hands the bytes over as an upgrade instead, as hyper does after `101 Switching Protocols` over HTTP/1.1 and
//! after `CONNECT` over HTTP/2, turns them into these two bodies: [`hyper::handoff`] for hyper and axum.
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

use crate::ApiError;

mod capture;
#[cfg(feature = "client")]
mod connect;
mod correlation;
mod decoder;
mod frame;
pub(crate) mod handshake;
#[cfg(feature = "hyper")]
pub mod hyper;
mod pointer;
mod senders;
#[cfg(feature = "client")]
mod session;
mod socket;
#[cfg(target_arch = "wasm32")]
mod wasm;

#[cfg(feature = "client")]
#[doc(hidden)]
pub use connect::Signer;
#[doc(hidden)]
#[doc(hidden)]
pub use correlation::{decode_correlated, decode_json, decode_none, encode_correlated, encode_json};
#[cfg(feature = "server")]
#[doc(hidden)]
pub use handshake::{Accepted, accept_socket, serve};
#[doc(hidden)]
pub use handshake::{HandshakeError, Opening, RefusedError, accept_key, is_upgrade, open};
#[doc(hidden)]
pub use senders::ChannelSender;
pub use senders::Senders;
#[cfg(feature = "client")]
#[doc(hidden)]
pub use session::Session;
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

/// `?` on an [`ApiError`] in a method of a channel closes the connection with `1011`.
///
/// The reason is the text of the status line of the error's response, such as `Internal Server Error`. An error event
/// records the body or the message of the error: the client gets none of it.
impl From<ApiError> for CloseFrame {
    fn from(e: ApiError) -> Self {
        if let Some(detail) = e.text().or(e.cause) {
            tracing::error!(error.detail = detail, "a method of the WebSocket failed");
        }
        Self::new(CloseCode::INTERNAL_ERROR, e.status.canonical_reason().unwrap_or_default())
    }
}

/// `?` on an [`ApiError`] in a method of a channel that replies: it closes as [`CloseFrame`] does, with no reply.
impl<R> From<ApiError> for Close<R> {
    fn from(e: ApiError) -> Self {
        CloseFrame::from(e).into()
    }
}

#[cfg(test)]
mod tests {
    use super::{ApiError, CloseCode, CloseFrame};

    /// An error of the shop's own code closes with `1011` and the status text of a `500`, never its message.
    #[test]
    fn an_api_error_closes_without_its_message() {
        let frame = CloseFrame::from(ApiError::from(std::io::Error::other("the stock database is down")));
        assert_eq!((frame.code(), frame.reason()), (CloseCode::INTERNAL_ERROR, "Internal Server Error"));
    }
}
