//! Text bodies and the text and errors that every other body is decoded and encoded with.

use std::fmt;

use crate::ClientError;

/// Returns a body that does not decode as [`ClientError::Decode`].
pub(crate) fn decode_err(status: Option<u16>, body: &[u8], e: impl fmt::Display) -> ClientError {
    decode_err_at(status, body, e, String::new())
}

/// Returns a body that does not decode at `pointer` as [`ClientError::Decode`].
pub(crate) fn decode_err_at(status: Option<u16>, body: &[u8], e: impl fmt::Display, pointer: String) -> ClientError {
    ClientError::Decode {
        status: status.and_then(|s| s.try_into().ok()),
        message: without_value(e),
        body: bytes::Bytes::copy_from_slice(body),
        pointer,
    }
}

/// Returns a response header that does not decode as [`ClientError::Decode`], with the response's `status` and `body`.
pub fn header_error(status: http::StatusCode, body: &bytes::Bytes, e: impl fmt::Display) -> ClientError {
    ClientError::Decode { status: Some(status), message: e.to_string(), body: body.clone(), pointer: String::new() }
}

/// Returns the message of a decode error without the value that it quotes. serde writes `invalid type: string "x",
/// expected i32`, which becomes `invalid type: expected i32`. So a value sent with the wrong type, such as a password,
/// never lands in an error body or in a log.
pub(crate) fn without_value(e: impl fmt::Display) -> String {
    let message = e.to_string();
    for kind in ["invalid type", "invalid value", "unknown variant"] {
        let Some(start) = message.find(kind) else { continue };
        let (before, rest) = message.split_at(start);
        let Some(end) = [", expected", ", there are no"].iter().find_map(|t| rest.rfind(t)) else { continue };
        let (_, rule) = rest.split_at(end + ", ".len());
        return format!("{before}{kind}: {rule}");
    }
    message
}

/// Returns the message of a JSON error without the ` at line N column M` that `serde_json` appends. A pointer says where.
pub(crate) fn without_position(e: &serde_json::Error) -> String {
    let message = e.to_string();
    let at = format!(" at line {} column {}", e.line(), e.column());
    message.strip_suffix(&at).map_or_else(|| message.clone(), str::to_owned)
}

/// Returns how many characters (Unicode scalar values) `s` has, as `chars().count()` does, in a constant too: the
/// length that `minLength` and `maxLength` count.
#[must_use]
pub const fn char_count(s: &str) -> usize {
    // Each character starts at a boundary: the boundaries before the end count them.
    let (mut i, mut n) = (0, 0);
    while i < s.len() {
        if s.is_char_boundary(i) {
            n += 1;
        }
        i += 1;
    }
    n
}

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
pub fn text_decode(status: Option<u16>, body: &[u8]) -> Result<String, ClientError> {
    utf8_text(status, body).map(str::to_owned)
}

/// Returns a body as text.
///
/// # Errors
/// The body is not UTF-8: a server answers 400 and a client reports a body that does not decode.
pub fn utf8_text(status: Option<u16>, body: &[u8]) -> Result<&str, ClientError> {
    utf8(body).ok_or_else(|| decode_err(status, body, "the body is not UTF-8"))
}

/// Returns `bytes` as text when they are UTF-8.
pub(crate) fn utf8(bytes: &[u8]) -> Option<&str> {
    simdutf8::basic::from_utf8(bytes).ok()
}

/// Decodes a string and returns what `parse` makes of it. The string is lent to `parse`: no `String` is allocated
/// for it unless the input has escapes.
///
/// # Errors
/// The value is not a string, or `parse` refuses it.
pub fn decode_str<'de, D, T, E>(d: D, parse: impl FnOnce(&str) -> Result<T, E>) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    E: fmt::Display,
{
    d.deserialize_str(Parse(parse))
}

/// The visitor of [`decode_str`].
struct Parse<F>(F);

impl<F, T, E> serde::de::Visitor<'_> for Parse<F>
where
    F: FnOnce(&str) -> Result<T, E>,
    E: fmt::Display,
{
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string")
    }

    fn visit_str<Err: serde::de::Error>(self, v: &str) -> Result<T, Err> {
        let Self(parse) = self;
        parse(v).map_err(Err::custom)
    }

    fn visit_bytes<Err: serde::de::Error>(self, v: &[u8]) -> Result<T, Err> {
        match utf8(v) {
            Some(s) => self.visit_str(s),
            None => Err(Err::invalid_value(serde::de::Unexpected::Bytes(v), &self)),
        }
    }
}

/// Appends each piece. That is what `out.push_str(&format!(..))` writes but without a `String` for each call.
pub(crate) fn push_all(out: &mut String, pieces: &[&str]) {
    for p in pieces {
        out.push_str(p);
    }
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

    /// A decode error keeps its rule and drops the value that it quotes.
    #[test]
    fn a_decode_error_drops_the_refused_value() {
        #[derive(Debug, serde::Deserialize)]
        enum Kind {
            Physical,
        }
        let wrong = |e: serde_json::Error| super::without_value(e);
        let typed = wrong(serde_json::from_str::<i32>(r#""many-SECRET""#).unwrap_err());
        assert_eq!(typed, "invalid type: expected i32 at line 1 column 13");
        let variant = wrong(serde_json::from_str::<Kind>(r#""SECRET""#).unwrap_err());
        assert_eq!(variant, "unknown variant: expected `Physical` at line 1 column 8");
        let value = wrong(serde_json::from_str::<u8>("-7").unwrap_err());
        assert_eq!(value, "invalid value: expected u8 at line 1 column 2");
    }
}
