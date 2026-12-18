//! Frames in, messages out: the receiving side of RFC 6455 without any I/O.

use bytes::{Buf, Bytes, BytesMut};

use super::frame::{FIN, LEN, LEN_16, LEN_64, MASK_LEN, MASKED, MAX_CONTROL, OPCODE, Opcode, RSV, apply_mask};
use super::{CloseCode, CloseFrame};

/// Which end of the connection decodes: a server receives masked frames, a client unmasked ones (section 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// Accepts the connection.
    Server,
    /// Opens the connection.
    Client,
}

/// What one or more frames add up to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// A whole text message, valid UTF-8.
    Text(String),
    /// A whole binary message.
    Binary(Bytes),
    /// A ping and the payload that its pong repeats.
    Ping(Bytes),
    /// A pong.
    Pong,
    /// The peer starts or answers the closing handshake.
    Close(Option<CloseFrame>),
}

/// Why the peer broke the protocol: the code and reason that the closing frame carries back (section 7.4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    /// `1002`, `1007` or `1009`.
    pub(crate) code: CloseCode,
    /// What the peer sent.
    pub(crate) reason: &'static str,
}

const fn violation(code: CloseCode, reason: &'static str) -> Violation {
    Violation { code, reason }
}

/// A text or binary message whose last fragment has not come yet.
struct Partial {
    text: bool,
    data: BytesMut,
    /// The length of the prefix of `data` that is checked UTF-8 up to a whole character.
    checked: usize,
}

/// The header of a frame whose payload is complete in the buffer.
struct Header {
    fin: bool,
    opcode: Opcode,
    mask: Option<[u8; MASK_LEN]>,
    /// Bytes from the start of the frame to its payload.
    start: usize,
    len: usize,
}

/// Turns the bytes of a connection into messages, pings, pongs and the close.
pub(crate) struct Decoder {
    role: Role,
    max_message: usize,
    buf: BytesMut,
    partial: Option<Partial>,
}

impl Decoder {
    /// Returns a decoder that refuses a message longer than `max_message` bytes with `1009`.
    pub(crate) fn new(role: Role, max_message: usize) -> Self {
        Self { role, max_message, buf: BytesMut::new(), partial: None }
    }

    /// Appends bytes that arrived.
    pub(crate) fn feed(&mut self, chunk: Bytes) {
        if self.buf.is_empty() {
            self.buf = chunk.into();
        } else {
            self.buf.extend_from_slice(&chunk);
        }
    }

    /// Returns the next event, or `None` until more bytes arrive.
    ///
    /// # Errors
    /// The peer broke the protocol. The connection then closes with the code of the [`Violation`].
    pub(crate) fn next_event(&mut self) -> Result<Option<Event>, Violation> {
        while let Some(header) = self.header()? {
            let end = header.start + header.len;
            // A frame that fills the buffer is taken whole: splitting it would share the buffer.
            let mut frame = if end == self.buf.len() { std::mem::take(&mut self.buf) } else { self.buf.split_to(end) };
            frame.advance(header.start);
            if let Some(key) = header.mask {
                apply_mask(&mut frame, key, 0);
            }
            if let Some(event) = self.apply(&header, frame)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    /// Returns the header of the first frame once all of the frame is in the buffer.
    fn header(&self) -> Result<Option<Header>, Violation> {
        let [first, second, ..] = self.buf[..] else { return Ok(None) };
        if first & RSV != 0 {
            return Err(violation(CloseCode::PROTOCOL_ERROR, "a reserved bit is set and no extension was agreed"));
        }
        let opcode =
            Opcode::from_bits(first & OPCODE).ok_or(violation(CloseCode::PROTOCOL_ERROR, "a reserved opcode"))?;
        let fin = first & FIN != 0;
        let masked = second & MASKED != 0;
        if masked != (self.role == Role::Server) {
            let reason = if masked { "a server frame is masked" } else { "a client frame is not masked" };
            return Err(violation(CloseCode::PROTOCOL_ERROR, reason));
        }
        let (len, mut start) = match second & LEN {
            LEN_16 => {
                let end = 2 + size_of::<u16>();
                let Some(bytes) = self.buf.get(2..end) else { return Ok(None) };
                (u64::from(u16::from_be_bytes([bytes[0], bytes[1]])), end)
            }
            LEN_64 => {
                let end = 2 + size_of::<u64>();
                let Some(bytes) = self.buf.get(2..end) else { return Ok(None) };
                let mut word = [0; size_of::<u64>()];
                word.copy_from_slice(bytes);
                (u64::from_be_bytes(word), end)
            }
            short => (u64::from(short), 2),
        };
        if opcode.is_control() && (!fin || len > MAX_CONTROL as u64) {
            return Err(violation(CloseCode::PROTOCOL_ERROR, "a control frame is fragmented or longer than 125 bytes"));
        }
        // A control frame between fragments does not join the message, and the 125 bytes above bound it.
        let so_far = self.partial.as_ref().map_or(0, |p| p.data.len());
        let fits = |len: &usize| opcode.is_control() || so_far.saturating_add(*len) <= self.max_message;
        let len = usize::try_from(len).ok().filter(fits);
        let len =
            len.ok_or(violation(CloseCode::MESSAGE_TOO_BIG, "the message is longer than this endpoint accepts"))?;
        let mask = if masked {
            let Some(key) = self.buf.get(start..start + MASK_LEN).and_then(|key| key.try_into().ok()) else {
                return Ok(None);
            };
            start += MASK_LEN;
            Some(key)
        } else {
            None
        };
        Ok((self.buf.len() >= start + len).then_some(Header { fin, opcode, mask, start, len }))
    }

    /// Adds one frame to the message in progress. Returns the event that it completes.
    fn apply(&mut self, header: &Header, payload: BytesMut) -> Result<Option<Event>, Violation> {
        match header.opcode {
            Opcode::Ping => Ok(Some(Event::Ping(payload.freeze()))),
            Opcode::Pong => Ok(Some(Event::Pong)),
            Opcode::Close => close_frame(&payload).map(|frame| Some(Event::Close(frame))),
            Opcode::Text | Opcode::Binary => {
                if self.partial.is_some() {
                    return Err(violation(CloseCode::PROTOCOL_ERROR, "a new message starts before the last one ended"));
                }
                let text = header.opcode == Opcode::Text;
                self.fragment(Partial { text, data: payload, checked: 0 }, header.fin)
            }
            Opcode::Continuation => {
                let Some(mut partial) = self.partial.take() else {
                    return Err(violation(
                        CloseCode::PROTOCOL_ERROR,
                        "a continuation frame without a message to continue",
                    ));
                };
                partial.data.extend_from_slice(&payload);
                self.fragment(partial, header.fin)
            }
        }
    }

    /// Checks the UTF-8 of a text message so far and returns the message once `fin` ends it.
    fn fragment(&mut self, mut partial: Partial, fin: bool) -> Result<Option<Event>, Violation> {
        if partial.text {
            partial.checked += checked_prefix(&partial.data[partial.checked..], fin)?;
        }
        if !fin {
            self.partial = Some(partial);
            return Ok(None);
        }
        let data = partial.data.freeze();
        if !partial.text {
            return Ok(Some(Event::Binary(data)));
        }
        let text = String::from_utf8(data.into())
            .map_err(|_not_utf8| violation(CloseCode::INVALID_FRAME_PAYLOAD_DATA, INVALID_UTF8))?;
        Ok(Some(Event::Text(text)))
    }
}

const INVALID_UTF8: &str = "a text message is not valid UTF-8";

/// Returns how many bytes of `data` are whole UTF-8 characters. An incomplete last character waits for the next
/// fragment unless `fin` ends the message. A byte that no character can contain fails at once (fail fast, section
/// 8.1).
fn checked_prefix(data: &[u8], fin: bool) -> Result<usize, Violation> {
    match simdutf8::compat::from_utf8(data) {
        Ok(_) => Ok(data.len()),
        Err(e) if e.error_len().is_none() && !fin => Ok(e.valid_up_to()),
        Err(_) => Err(violation(CloseCode::INVALID_FRAME_PAYLOAD_DATA, INVALID_UTF8)),
    }
}

/// Decodes the payload of a close frame: nothing, or a code and a UTF-8 reason (section 5.5.1).
fn close_frame(payload: &[u8]) -> Result<Option<CloseFrame>, Violation> {
    let Some((code, reason)) = payload.split_first_chunk::<2>() else {
        return if payload.is_empty() {
            Ok(None)
        } else {
            Err(violation(CloseCode::PROTOCOL_ERROR, "a close frame of one byte"))
        };
    };
    let code = CloseCode::new(u16::from_be_bytes(*code))
        .ok_or_else(|| violation(CloseCode::PROTOCOL_ERROR, "a close code that no endpoint may send"))?;
    let reason = std::str::from_utf8(reason)
        .map_err(|_not_utf8| violation(CloseCode::INVALID_FRAME_PAYLOAD_DATA, INVALID_UTF8))?;
    Ok(Some(CloseFrame::new(code, reason)))
}

#[cfg(test)]
mod tests {
    use super::super::frame::encode;
    use super::*;

    const KEY: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];

    fn frames(parts: &[(bool, Opcode, &[u8])]) -> BytesMut {
        let mut out = BytesMut::new();
        for (fin, opcode, payload) in parts {
            encode(&mut out, *fin, *opcode, payload, Some(KEY));
        }
        out
    }

    fn decode_all(bytes: &[u8]) -> Result<Vec<Event>, Violation> {
        let mut decoder = Decoder::new(Role::Server, 1 << 20);
        let mut events = vec![];
        // One byte at a time: a frame split anywhere decodes the same.
        for byte in bytes {
            decoder.feed(Bytes::copy_from_slice(&[*byte]));
            while let Some(event) = decoder.next_event()? {
                events.push(event);
            }
        }
        Ok(events)
    }

    #[test]
    fn fragments_with_a_ping_between_them_give_the_ping_then_the_message() {
        let bytes = frames(&[
            (false, Opcode::Text, b"Hel"),
            (true, Opcode::Ping, b"beat"),
            (true, Opcode::Continuation, b"lo"),
        ]);
        let events = decode_all(&bytes).unwrap();
        assert_eq!(events, [Event::Ping(Bytes::from_static(b"beat")), Event::Text("Hello".to_owned())]);
    }

    #[test]
    fn a_character_split_across_fragments_is_valid() {
        let euro = "€".as_bytes();
        let bytes = frames(&[(false, Opcode::Text, &euro[..1]), (true, Opcode::Continuation, &euro[1..])]);
        assert_eq!(decode_all(&bytes).unwrap(), [Event::Text("€".to_owned())]);
    }

    #[test]
    fn an_invalid_byte_fails_before_the_message_ends() {
        let bytes = frames(&[(false, Opcode::Text, &[0xFF])]);
        assert_eq!(decode_all(&bytes).unwrap_err().code, CloseCode::INVALID_FRAME_PAYLOAD_DATA);
    }

    #[test]
    fn protocol_errors_carry_their_close_code() {
        let unmasked = {
            let mut out = BytesMut::new();
            encode(&mut out, true, Opcode::Text, b"x", None);
            out
        };
        let cases: [(&str, BytesMut, CloseCode); 5] = [
            ("unmasked", unmasked, CloseCode::PROTOCOL_ERROR),
            ("lone continuation", frames(&[(true, Opcode::Continuation, b"x")]), CloseCode::PROTOCOL_ERROR),
            ("fragmented ping", frames(&[(false, Opcode::Ping, b"")]), CloseCode::PROTOCOL_ERROR),
            ("one-byte close", frames(&[(true, Opcode::Close, &[3])]), CloseCode::PROTOCOL_ERROR),
            ("reserved close code", frames(&[(true, Opcode::Close, &[0x03, 0xED])]), CloseCode::PROTOCOL_ERROR),
        ];
        for (name, bytes, code) in cases {
            assert_eq!(decode_all(&bytes).unwrap_err().code, code, "{name}");
        }
    }

    #[test]
    fn a_message_over_the_limit_fails_on_its_header() {
        let mut decoder = Decoder::new(Role::Server, 4);
        let bytes = frames(&[(true, Opcode::Binary, b"12345")]);
        decoder.feed(Bytes::copy_from_slice(&bytes[..6]));
        assert_eq!(decoder.next_event().unwrap_err().code, CloseCode::MESSAGE_TOO_BIG);
    }

    /// A limit under 125 bytes bounds messages only: a close frame with a longer reason still arrives.
    #[test]
    fn a_control_frame_passes_a_message_limit_under_its_own() {
        let mut decoder = Decoder::new(Role::Server, 4);
        decoder.feed(frames(&[(true, Opcode::Close, b"\x03\xE8the shop closes for the night")]).freeze());
        let close = CloseFrame::new(CloseCode::NORMAL_CLOSURE, "the shop closes for the night");
        assert_eq!(decoder.next_event().unwrap(), Some(Event::Close(Some(close))));
    }

    /// A payload decodes whole behind a 7-bit, 16-bit or 64-bit length.
    #[test]
    fn a_payload_of_each_length_form_decodes_whole() {
        for len in [125, 126, 0xFFFF, 0x1_0000] {
            let payload = vec![7; len];
            let mut decoder = Decoder::new(Role::Server, 1 << 20);
            decoder.feed(frames(&[(true, Opcode::Binary, &payload)]).freeze());
            assert_eq!(decoder.next_event().unwrap(), Some(Event::Binary(Bytes::from(payload))), "{len} bytes");
        }
    }

    /// A control frame carries up to 125 bytes.
    #[test]
    fn a_ping_carries_125_bytes_and_no_more() {
        let longest = [1; 125];
        let events = decode_all(&frames(&[(true, Opcode::Ping, &longest)])).unwrap();
        assert_eq!(events, [Event::Ping(Bytes::copy_from_slice(&longest))]);
        let longer = decode_all(&frames(&[(true, Opcode::Ping, &[1; 126])]));
        assert_eq!(longer.unwrap_err().code, CloseCode::PROTOCOL_ERROR);
    }

    #[test]
    fn a_close_frame_gives_its_code_and_reason() {
        let bytes = frames(&[(true, Opcode::Close, b"\x03\xE8bye")]);
        let close = CloseFrame::new(CloseCode::NORMAL_CLOSURE, "bye");
        assert_eq!(decode_all(&bytes).unwrap(), [Event::Close(Some(close))]);
    }
}
