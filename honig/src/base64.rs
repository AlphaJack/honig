//! Base64, standard and URL-safe. encodify does the work, with SIMD where the CPU has it.

use encodify::base64::{self as engine, Base64, Padding};
#[cfg(feature = "base64")]
use serde::de::Deserializer;
#[cfg(feature = "base64")]
use serde::{Deserialize, Serialize, Serializer};

/// Writes padding and decodes text with or without it.
const STANDARD: Base64 = engine::STANDARD.with_padding(Padding::Optional);

/// Writes no padding and decodes text with or without it.
const URL_SAFE: Base64 = engine::URL_SAFE.with_padding(Padding::Optional);

/// Returns standard base64 with padding.
pub fn base64(input: &[u8]) -> String {
    STANDARD.encode(input)
}

/// Decodes standard base64 with or without padding. `None` on an invalid character or on bits a last character
/// carries past the data.
pub fn unbase64(input: &str) -> Option<Vec<u8>> {
    STANDARD.decode(input).ok()
}

/// Decodes base64 that MIME broke into lines (RFC 2045 section 6.8). Whitespace anywhere is skipped. `None` on any
/// other character that is not base64.
pub(crate) fn unbase64_mime(text: &[u8]) -> Option<Vec<u8>> {
    engine::MIME.decode(text).ok()
}

/// Returns URL-safe base64 without padding (RFC 4648 section 5) for PKCE and `base64url`.
pub(crate) fn base64url(bytes: &[u8]) -> String {
    engine::URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes URL-safe base64 with or without padding. `None` on a character of the standard alphabet.
pub(crate) fn unbase64url(text: &str) -> Option<Vec<u8>> {
    URL_SAFE.decode(text).ok()
}
#[cfg(feature = "base64")]
/// Bytes in a string with `contentEncoding: base64url`. It uses the URL-safe
/// alphabet (`-` and `_`) without padding. Decoding also accepts padding.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Base64Url(pub Vec<u8>);

#[cfg(feature = "base64")]
impl From<Vec<u8>> for Base64Url {
    fn from(v: Vec<u8>) -> Self {
        Self(v)
    }
}

#[cfg(feature = "base64")]
impl From<Base64Url> for Vec<u8> {
    fn from(b: Base64Url) -> Self {
        b.0
    }
}

#[cfg(feature = "base64")]
impl AsRef<[u8]> for Base64Url {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(feature = "base64")]
impl Serialize for Base64Url {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64url(&self.0))
    }
}

#[cfg(feature = "base64")]
impl<'de> Deserialize<'de> for Base64Url {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <String as Deserialize>::deserialize(d)?;
        unbase64url(s.trim())
            .map(Self)
            .ok_or_else(|| crate::violation::fail(crate::Keyword::Format, "value is not base64url"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_with_or_without_padding_at_every_length() {
        assert_eq!(unbase64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(unbase64("aGVsbG8"), Some(b"hello".to_vec()));
        assert_eq!(unbase64("aGV*bG8="), None);
        for len in 0..=64_u8 {
            let data: Vec<u8> = (0..len).map(|i| i.wrapping_mul(37)).collect();
            assert_eq!(unbase64(&base64(&data)), Some(data.clone()), "{len} bytes");
            assert_eq!(unbase64(base64(&data).trim_end_matches('=')), Some(data), "{len} bytes unpadded");
        }
    }

    /// MIME breaks base64 into lines. A line need not end on a whole group, and stray spaces or tabs are skipped too.
    #[test]
    fn mime_base64_skips_whitespace_anywhere() {
        let data: Vec<u8> = (0..=200_u8).collect();
        let text = base64(&data);
        for width in [4, 5, 7, 76] {
            let wrapped: Vec<u8> = text.as_bytes().chunks(width).flat_map(|l| [l, b"\r\n"].concat()).collect();
            assert_eq!(unbase64_mime(&wrapped), Some(data.clone()), "lines of {width}");
        }
        assert_eq!(unbase64_mime(b"aGVs bG8=\n"), Some(b"hello".to_vec()));
        assert_eq!(unbase64_mime(b"\taGVs\nbG8\n\n"), Some(b"hello".to_vec()));
        assert_eq!(unbase64_mime(b"aGVs\r\nb*8="), None);
        assert_eq!(unbase64_mime(b""), Some(vec![]));
    }

    #[test]
    fn an_equals_sign_inside_the_text_is_refused() {
        assert_eq!(unbase64("aGVs=bG8="), None);
    }

    /// RFC 4648 section 3.5 lets a decoder refuse them. `aGVsbG8=` is the only text for `hello`.
    #[test]
    fn bits_left_over_in_the_last_character_are_refused() {
        assert_eq!(unbase64("aGVsbG9="), None);
    }

    #[test]
    fn pkce_uses_the_url_safe_alphabet_without_padding() {
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[cfg(feature = "base64")]
    #[test]
    fn base64url_bytes_convert_to_and_from_plain_bytes() {
        let u = Base64Url::from(b"xy".to_vec());
        assert_eq!(u.as_ref(), b"xy");
        assert_eq!(Vec::<u8>::from(u), b"xy");
    }
}
