//! The close frame of a WebSocket (RFC 6455 section 5.5.1), which [`crate::websocket`] sends and the reconnect of a
//! client in [`crate::ClientError`] reports.

use std::fmt;

/// The status code of a close frame (RFC 6455 section 7.4): one that an endpoint may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CloseCode(u16);

impl CloseCode {
    /// `1000`: the purpose of the connection is fulfilled.
    pub const NORMAL_CLOSURE: Self = Self(1000);
    /// `1001`: the endpoint goes away, such as a server going down.
    pub const GOING_AWAY: Self = Self(1001);
    /// `1002`: the peer broke the protocol.
    pub const PROTOCOL_ERROR: Self = Self(1002);
    /// `1003`: a message of a type that the endpoint does not accept, such as binary where it accepts text.
    pub const UNSUPPORTED_DATA: Self = Self(1003);
    /// `1007`: a message that its type does not allow, such as text that is not UTF-8 or JSON that the channel does
    /// not declare.
    pub const INVALID_FRAME_PAYLOAD_DATA: Self = Self(1007);
    /// `1008`: a message that the endpoint refuses by its policy.
    pub const POLICY_VIOLATION: Self = Self(1008);
    /// `1009`: a message longer than the endpoint accepts.
    pub const MESSAGE_TOO_BIG: Self = Self(1009);
    /// `1011`: the server met a condition that stopped it.
    pub const INTERNAL_ERROR: Self = Self(1011);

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

#[cfg(test)]
mod tests {
    use super::{CloseCode, CloseFrame};

    /// A code shows as its number.
    #[test]
    fn a_code_shows_as_its_number() {
        assert_eq!(CloseCode::INTERNAL_ERROR.to_string(), "1011");
    }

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
