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
    if let Some(text) = crate::value::scalar::scalar_text(&value) {
        return Ok(text.into_bytes());
    }
    Ok(crate::error::to_value(&value)?.to_string().into_bytes())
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
    use super::{text_decode, text_encode, text_encode_as};

    #[test]
    fn a_text_body_is_its_utf8_bytes() {
        assert_eq!(text_encode("hé"), "hé".as_bytes());
        assert_eq!(text_encode(""), b"");
        assert!(text_decode(None, b"h\xFF").is_err(), "invalid UTF-8 is refused, not replaced");
    }

    /// A number that JSON cannot write is an error, as in a JSON body, not the text `null`.
    #[test]
    fn a_text_body_refuses_a_number_that_json_cannot_write() {
        assert_eq!(text_encode_as(1.5).unwrap(), b"1.5");
        assert!(text_encode_as(f64::NAN).is_err());
    }

    /// A string loses its quotes and any other value is its JSON.
    #[test]
    fn a_text_body_of_a_type_is_its_json_without_the_quotes_of_a_string() {
        assert_eq!(text_encode_as("say \"h\u{e9}\"").unwrap(), "say \"h\u{e9}\"".as_bytes());
        assert_eq!(text_encode_as(None::<u8>).unwrap(), b"null");
        assert_eq!(text_encode_as([1, 2]).unwrap(), b"[1,2]");
    }
}
