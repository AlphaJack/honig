//! Positional `multipart/*` bodies (`multipart/mixed` and the like): one part per array item.

use bytes::Bytes;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::multipart::{assemble, media_type};
use super::part_value::PartValue;
use super::parts::{Part, boundary_of, parts, positional_part, transfer_decode};
use crate::ClientError;
use crate::binary::{raw_mark, raw_part, raw_parts};
use crate::error::to_value;
use crate::media::{json_type, media_essence};
use crate::text::{DecodeError, DecodeSide, utf8};

/// Encodes positional multipart: one part per array item.
///
/// `types` maps a position or `"*"` to a content
/// type. `("prefix", n)` marks a trailing list. Returns (content type, body).
/// Errors: the value is not an array or does not encode.
pub fn mixed_encode<T: Serialize>(
    v: &T,
    media: &str,
    types: &[(&str, &str)],
) -> Result<(String, Vec<u8>), ClientError> {
    raw_parts(|| mixed_encode_in(v, media, types))
}

/// Returns [`mixed_encode`] inside its conversion.
fn mixed_encode_in<T: Serialize>(v: &T, media: &str, types: &[(&str, &str)]) -> Result<(String, Vec<u8>), ClientError> {
    let value = to_value(v)?;
    let Value::Array(mut items) = value else {
        return Err(ClientError::Encode(format!("{media} body must be an array")));
    };
    let prefix = types.iter().find(|(k, _)| *k == "prefix").and_then(|(_, n)| n.parse::<usize>().ok());
    if let Some(n) = prefix
        && items.len() == n + 1
        && let Some(Value::Array(rest)) = items.pop()
    {
        items.extend(rest);
    }
    let mut parts = Vec::new();
    for (i, x) in items.iter().enumerate() {
        let mut index = itoa::Buffer::new();
        let index = index.format(i);
        let declared = types
            .iter()
            .find(|(k, _)| *k == index)
            .or_else(|| types.iter().find(|(k, _)| *k == "*"))
            .map(|(_, ct)| *ct);
        let (ct, data) = match x {
            Value::String(s) => match raw_part(s).map(|p| Vec::from(p.bytes)) {
                Some(raw) => (declared.unwrap_or("application/octet-stream"), raw),
                None if declared.is_some_and(json_type) => (declared.unwrap_or_default(), x.to_string().into_bytes()),
                None => (declared.filter(|d| d.starts_with("text/")).unwrap_or("text/plain"), s.clone().into_bytes()),
            },
            // Structured values travel as JSON. A non-JSON declared type
            // (a nested multipart) cannot carry them. So JSON wins.
            other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
                (declared.filter(|d| json_type(d)).unwrap_or("application/json"), other.to_string().into_bytes())
            }
        };
        parts.push((format!("Content-Type: {}\r\n", media_type(ct)?), data));
    }
    let base = media_essence(media);
    let base = if base.contains('*') { "multipart/mixed" } else { base };
    Ok(assemble(base, &parts))
}

/// Decodes a positional multipart body (see [`mixed_encode`]). `prefix` groups the rest into a list.
/// Errors: no boundary or the parts do not fit `T`.
pub fn mixed_decode<T: DeserializeOwned, S: DecodeSide>(
    side: S,
    content_type: &str,
    body: impl Into<Bytes>,
    prefix: Option<usize>,
) -> Result<T, S::Error> {
    let body = body.into();
    raw_parts(|| mixed_decode_in(content_type, &body, prefix)).map_err(|e| side.fail(e))
}

/// Returns [`mixed_decode`] inside its conversion.
fn mixed_decode_in<T: DeserializeOwned>(
    content_type: &str,
    body: &Bytes,
    prefix: Option<usize>,
) -> Result<T, DecodeError> {
    let boundary =
        boundary_of(content_type).ok_or_else(|| DecodeError::malformed(body, "multipart body without boundary"))?;
    let parts = parts(body, boundary).map_err(|e| DecodeError::malformed(body, e))?;
    let value = || {
        let mut items: Vec<PartValue<'_>> = parts.iter().map(item).collect();
        if let Some(n) = prefix {
            let rest = items.split_off(n.min(items.len()));
            items.push(PartValue::List(rest));
        }
        PartValue::List(items)
    };
    T::deserialize(value()).or_else(|_| T::deserialize(value().explained())).map_err(|e| refused(body, &parts, e))
}

/// Decodes one part of a positional multipart body, headers included, as [`mixed_decode`] decodes each part.
pub(crate) fn mixed_part_decode<T: DeserializeOwned, S: DecodeSide>(side: S, chunk: &[u8]) -> Result<T, S::Error> {
    raw_parts(|| {
        let bytes = Bytes::copy_from_slice(chunk);
        let mut part = positional_part(&bytes, &bytes).map_err(|e| DecodeError::malformed(chunk, e))?;
        transfer_decode(&mut part).map_err(|e| DecodeError::malformed(chunk, e))?;
        T::deserialize(item(&part))
            .or_else(|_| T::deserialize(item(&part).explained()))
            .map_err(|e| refused(chunk, std::slice::from_ref(&part), e))
    })
    .map_err(|e| side.fail(e))
}

/// Returns `part` as the value of an item: JSON, text or raw bytes by its `Content-Type`.
fn item<'p>(part: &'p Part<'_>) -> PartValue<'p> {
    let ct = part.content_type.map_or_else(|| "text/plain".to_owned(), |v| v.trim().to_ascii_lowercase());
    if json_type(&ct) {
        return PartValue::Json { text: &part.data, whole: true, explain: false };
    }
    // A binary part is never text: no UTF-8 pass over its bytes.
    match ct.starts_with("text/").then(|| utf8(&part.data)).flatten() {
        Some(text) => PartValue::Text(text),
        None => PartValue::Value(Value::String(raw_mark(&part.data, None, Some(ct.as_str())))),
    }
}

/// Returns the error of `body`, whose `parts` did not decode: a JSON part that is no JSON is malformed.
fn refused(body: &[u8], parts: &[Part<'_>], e: impl std::fmt::Display) -> DecodeError {
    let syntax = parts.iter().filter(|p| p.content_type.is_some_and(json_type)).find_map(|p| {
        crate::json::reread(&p.data, |d| {
            <serde::de::IgnoredAny as serde::Deserialize>::deserialize(&mut *d)?;
            crate::json::end(d, &p.data)
        })
        .err()
    });
    match syntax {
        Some(syntax) => DecodeError::malformed(body, format!("a JSON part: {syntax}")),
        None => DecodeError::invalid(body, e),
    }
}

#[cfg(test)]
mod tests {
    /// A part declared JSON whose bytes are not JSON is a decode error, not the text of a string.
    #[test]
    fn a_part_declared_json_that_does_not_parse_is_an_error() {
        let body = b"--b\r\ncontent-type: application/json\r\n\r\n{not json\r\n--b--\r\n";
        let decoded =
            super::mixed_decode::<Vec<serde_json::Value>, _>(Some(400), "multipart/mixed; boundary=b", &body[..], None);
        assert!(decoded.is_err(), "{decoded:?}");
    }

    /// A JSON part of the wrong type is an error that quotes none of the part.
    #[test]
    fn a_json_part_of_another_type_is_not_quoted() {
        let body = b"--b\r\ncontent-type: application/json\r\n\r\n\"Panel lamp\"\r\n--b--\r\n";
        let decoded = super::mixed_decode::<Vec<u32>, _>(Some(400), "multipart/mixed; boundary=b", &body[..], None);
        let error = decoded.unwrap_err().to_string();
        assert!(!error.contains('"') && !error.contains("lamp"), "{error}");
    }

    #[test]
    fn a_delimiter_one_byte_into_the_body_does_not_start_a_part() {
        let body = b"X--b\r\ncontent-type: text/plain\r\n\r\na\r\n--b--\r\n";
        let decoded = super::mixed_decode::<Vec<String>, _>(Some(200), "multipart/mixed; boundary=b", &body[..], None);
        assert!(decoded.as_ref().is_ok_and(Vec::is_empty), "{decoded:?}");
    }

    /// A string part declared JSON is a JSON string. Without a declared type it is plain text.
    #[test]
    fn a_string_declared_json_is_quoted() {
        let (_, body) = super::mixed_encode(&["a", "b"], "multipart/mixed", &[("0", "application/json")]).unwrap();
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("application/json\r\n\r\n\"a\"\r\n"), "{text}");
        assert!(text.contains("text/plain\r\n\r\nb\r\n"), "{text}");
    }

    /// A JSON prefix then one part per item, each of the item type, with raw bytes and not base64. It decodes back.
    #[test]
    fn a_prefix_and_its_items_are_one_part_each() {
        use crate::Binary;
        let body = (
            serde_json::json!({"photographer": "Studio North"}),
            vec![Binary::from(vec![0xff, 0xd8, 0]), Binary::from(vec![1, 2])],
        );
        let types = [("0", "application/json"), ("*", "image/jpeg"), ("prefix", "1")];
        let (ct, bytes) = super::mixed_encode(&body, "multipart/mixed", &types).unwrap();
        assert!(ct.starts_with("multipart/mixed; boundary="), "{ct}");
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(text.matches("Content-Type: image/jpeg").count(), 2, "{text}");
        assert_eq!(text.matches("Content-Type: application/json").count(), 1, "{text}");
        assert!(bytes.windows(3).any(|w| w == [0xff, 0xd8, 0]), "raw image bytes, not base64");
        let back: (serde_json::Value, Vec<Binary>) = super::mixed_decode(Some(200), &ct, bytes, Some(1)).unwrap();
        assert_eq!(back, body);
    }
}
