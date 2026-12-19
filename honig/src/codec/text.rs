//! Text bodies.

use crate::ClientError;
use crate::text::{DecodeSide, utf8_text};

/// Encodes a text body.
pub fn text_encode(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

/// Encodes a text body from `T`, the type of its schema: a string as it is, any other value as its JSON text.
///
/// # Errors
/// `T` does not encode.
pub fn text_encode_as<T: serde::Serialize>(value: T) -> Result<Vec<u8>, ClientError> {
    let value = serde_json::to_value(value).map_err(|e| ClientError::Encode(e.to_string()))?;
    Ok(value.as_str().map_or_else(|| value.to_string(), str::to_owned).into_bytes())
}

/// Decodes a text body.
///
/// # Errors
/// The body is not UTF-8.
pub fn text_decode<S: DecodeSide>(side: S, body: &[u8]) -> Result<String, S::Error> {
    utf8_text(side, body).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{text_decode, text_encode};

    #[test]
    fn a_text_body_is_its_utf8_bytes() {
        assert_eq!(text_encode("hé"), "hé".as_bytes());
        assert_eq!(text_encode(""), b"");
        assert!(text_decode(None, b"h\xFF").is_err(), "invalid UTF-8 is refused, not replaced");
    }
}
