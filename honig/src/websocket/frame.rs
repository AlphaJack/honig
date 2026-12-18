//! The frame of RFC 6455 section 5.2: its header, its mask and its encoding.

use bytes::{BufMut, BytesMut};

/// The kind of a frame (RFC 6455 section 5.2, `opcode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opcode {
    /// A later fragment of a text or binary message.
    Continuation,
    /// The first fragment of a text message.
    Text,
    /// The first fragment of a binary message.
    Binary,
    /// The closing handshake.
    Close,
    /// A keepalive that asks for a pong.
    Ping,
    /// The answer to a ping, or a keepalive that asks for nothing.
    Pong,
}

impl Opcode {
    /// Every opcode that is not reserved.
    const ALL: [Self; 6] = [Self::Continuation, Self::Text, Self::Binary, Self::Close, Self::Ping, Self::Pong];

    /// Returns the opcode of these four bits. `None` for the reserved ones.
    pub(crate) fn from_bits(bits: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|opcode| opcode.bits() == bits)
    }

    /// Returns the four bits of the opcode.
    const fn bits(self) -> u8 {
        match self {
            Self::Continuation => 0x0,
            Self::Text => 0x1,
            Self::Binary => 0x2,
            Self::Close => 0x8,
            Self::Ping => 0x9,
            Self::Pong => 0xA,
        }
    }

    /// Is it a control frame (section 5.5)? Control frames are never fragmented and carry at most 125 bytes.
    pub(crate) const fn is_control(self) -> bool {
        matches!(self, Self::Close | Self::Ping | Self::Pong)
    }
}

/// The most bytes that a control frame carries (section 5.5).
pub(crate) const MAX_CONTROL: usize = 125;

/// The bit of the first byte that ends a message.
pub(crate) const FIN: u8 = 0x80;
/// The bits of the first byte that an extension would use.
pub(crate) const RSV: u8 = 0x70;
/// The bits of the first byte that hold the opcode.
pub(crate) const OPCODE: u8 = 0x0F;
/// The bit of the second byte that says the payload is masked.
pub(crate) const MASKED: u8 = 0x80;
/// The bits of the second byte that hold the length, or one of the markers below.
pub(crate) const LEN: u8 = 0x7F;
/// The most bytes that the second byte gives as the length itself.
pub(crate) const MAX_SHORT: usize = 125;
/// The length marker of a length in the next 2 bytes.
pub(crate) const LEN_16: u8 = 126;
/// The length marker of a length in the next 8 bytes.
pub(crate) const LEN_64: u8 = 127;
/// The most bytes that a 2-byte length gives.
const MAX_16: usize = u16::MAX as usize;
/// The bytes of a masking key.
pub(crate) const MASK_LEN: usize = 4;
/// The bytes masked at once.
const WORD: usize = size_of::<u64>();

/// XORs `data` with `key`, starting at byte `offset` of the payload (section 5.3).
pub(crate) fn apply_mask(data: &mut [u8], key: [u8; MASK_LEN], offset: usize) {
    let mut key = key;
    key.rotate_left(offset % MASK_LEN);
    let mut twice = [0; WORD];
    twice[..MASK_LEN].copy_from_slice(&key);
    twice[MASK_LEN..].copy_from_slice(&key);
    let wide = u64::from_ne_bytes(twice);
    let (words, rest) = data.as_chunks_mut::<WORD>();
    for word in words {
        *word = (u64::from_ne_bytes(*word) ^ wide).to_ne_bytes();
    }
    for (byte, k) in rest.iter_mut().zip(key.iter().cycle()) {
        *byte ^= k;
    }
}

/// Returns how many bytes [`encode`] appends for `len` bytes of payload.
pub(crate) const fn encoded_len(len: usize, masked: bool) -> usize {
    let extended = if len <= MAX_SHORT {
        0
    } else if len <= MAX_16 {
        size_of::<u16>()
    } else {
        size_of::<u64>()
    };
    2 + extended + if masked { MASK_LEN } else { 0 } + len
}

/// Appends one frame to `out`: its header, then `payload`, masked with `mask` when a client sends it.
pub(crate) fn encode(out: &mut BytesMut, fin: bool, opcode: Opcode, payload: &[u8], mask: Option<[u8; MASK_LEN]>) {
    out.reserve(encoded_len(payload.len(), mask.is_some()));
    out.put_u8(if fin { FIN } else { 0 } | opcode.bits());
    let masked = if mask.is_some() { MASKED } else { 0 };
    match payload.len() {
        len @ 0..=MAX_SHORT => out.put_u8(masked | u8::try_from(len).unwrap_or(LEN)),
        len @ ..=MAX_16 => {
            out.put_u8(masked | LEN_16);
            out.put_u16(u16::try_from(len).unwrap_or(u16::MAX));
        }
        len => {
            out.put_u8(masked | LEN_64);
            out.put_u64(len as u64);
        }
    }
    let start = out.len();
    if let Some(key) = mask {
        out.put_slice(&key);
    }
    let body = start + mask.map_or(0, |key| key.len());
    out.put_slice(payload);
    if let Some(key) = mask {
        apply_mask(&mut out[body..], key, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_applied_twice_restores_the_payload_from_any_offset() {
        let original: Vec<u8> = (0..=255).collect();
        for offset in 0..9 {
            let mut data = original.clone();
            apply_mask(&mut data, [1, 2, 3, 4], offset);
            let expected: Vec<u8> =
                original.iter().enumerate().map(|(i, b)| b ^ [1, 2, 3, 4][(i + offset) % 4]).collect();
            assert_eq!(data, expected, "offset {offset}");
            apply_mask(&mut data, [1, 2, 3, 4], offset);
            assert_eq!(data, original, "offset {offset}");
        }
    }

    #[test]
    fn the_length_takes_7_16_or_64_bits() {
        for (len, header) in [(125, 2), (126, 4), (0xFFFF, 4), (0x1_0000, 10)] {
            let mut out = BytesMut::new();
            encode(&mut out, true, Opcode::Binary, &vec![0; len], None);
            assert_eq!(out.len(), header + len, "{len} bytes");
        }
    }

    /// [`encoded_len`] is what [`encode`] appends, masked or not, in each length form; the mask bit stays set.
    #[test]
    fn the_encoded_length_is_what_encode_appends() {
        for len in [0, 125, 126, 0xFFFF, 0x1_0000] {
            for mask in [None, Some([1, 2, 3, 4])] {
                let mut out = BytesMut::new();
                encode(&mut out, true, Opcode::Binary, &vec![0; len], mask);
                assert_eq!(encoded_len(len, mask.is_some()), out.len(), "{len} bytes, mask {mask:?}");
                assert_eq!(out[1] & MASKED != 0, mask.is_some(), "{len} bytes, mask {mask:?}");
            }
        }
    }

    #[test]
    fn rfc_6455_examples_encode_byte_for_byte() {
        // Section 5.7: a single-frame unmasked text message and a masked one.
        let mut unmasked = BytesMut::new();
        encode(&mut unmasked, true, Opcode::Text, b"Hello", None);
        assert_eq!(&unmasked[..], [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f]);
        let mut masked = BytesMut::new();
        encode(&mut masked, true, Opcode::Text, b"Hello", Some([0x37, 0xfa, 0x21, 0x3d]));
        assert_eq!(&masked[..], [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58]);
    }
}
