//! The JSON engine behind `json_decode` and `json_encode`. It is `serde_json` or `sonic-rs` with the `simd` feature on
//! the targets that it has SIMD for. A body that fails to decode is decoded again by `serde_json`. That says where.

#[cfg(not(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod plain;
#[cfg(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod sonic;

#[cfg(not(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64"))))]
use plain as imp;
#[cfg(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64")))]
use sonic as imp;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::ClientError;

pub(crate) use imp::{from_slice, to_writer};

/// Returns the text that a value of a format writes: what its length and `pattern` are checked on. A value that
/// does not write a string has an empty text.
pub fn format_text<T: Serialize + ?Sized>(v: &T) -> FormatText {
    let mut text = FormatText { inline: [0; INLINE], len: 0, spilled: Vec::new(), quoted: true };
    let unescaped = match (serde_json::to_writer(&mut text, v), text.json()) {
        (Ok(()), [b'"', inner @ .., b'"']) if !inner.contains(&b'\\') => return text,
        (Ok(()), json @ [b'"', ..]) => {
            serde_json::from_slice::<String>(json).map(String::into_bytes).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    FormatText { len: 0, spilled: unescaped, quoted: false, ..text }
}

/// The bytes of a [`FormatText`] kept on the stack.
const INLINE: usize = 64;

/// The text of a value of a format. It is on the stack unless it is longer than 62 bytes or has an escape.
#[derive(Debug)]
pub struct FormatText {
    inline: [u8; INLINE],
    len: usize,
    spilled: Vec<u8>,
    quoted: bool,
}

impl FormatText {
    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        let json = self.json();
        let text = if self.quoted { &json[1..json.len() - 1] } else { json };
        crate::text::utf8(text).unwrap_or_default()
    }

    /// The bytes written: the JSON string with its quotes while `quoted`.
    fn json(&self) -> &[u8] {
        if self.spilled.is_empty() { &self.inline[..self.len] } else { &self.spilled }
    }
}

impl std::io::Write for FormatText {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let end = self.len + bytes.len();
        if self.spilled.is_empty() && end <= INLINE {
            self.inline[self.len..end].copy_from_slice(bytes);
            self.len = end;
        } else {
            if self.spilled.is_empty() {
                self.spilled.extend_from_slice(&self.inline[..self.len]);
            }
            self.spilled.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Writes a value as compact JSON: the body of a response in the `Display` of its error.
#[derive(Debug)]
pub struct JsonText<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + ?Sized> std::fmt::Display for JsonText<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match serde_json::to_string(self.0) {
            Ok(text) => f.write_str(&text),
            Err(e) => write!(f, "a body that does not encode: {e}"),
        }
    }
}

/// Converts a value to JSON. Failures become [`ClientError::Encode`].
pub fn to_value<T: Serialize + ?Sized>(v: &T) -> Result<Value, ClientError> {
    serde_json::to_value(crate::finite::Finite(v)).map_err(|e| ClientError::Encode(e.to_string()))
}

/// Adds `k` to an object. A key that it already has gets one more value and its values become a list.
pub(crate) fn push_multi(o: &mut Map<String, Value>, k: String, v: Value) {
    match o.get_mut(&k) {
        Some(Value::Array(a)) => a.push(v),
        Some(existing) => {
            let prev = existing.take();
            *existing = Value::Array(vec![prev, v]);
        }
        None => {
            o.insert(k, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::format_text;

    #[test]
    fn a_format_text_is_the_string_that_the_value_writes() {
        let long = "x".repeat(100);
        assert_eq!(format_text("192.0.2.1").as_str(), "192.0.2.1");
        assert_eq!(format_text(&long).as_str(), long);
        assert_eq!(format_text("a \"quoted\" \\ text").as_str(), "a \"quoted\" \\ text");
        assert_eq!(format_text(&7).as_str(), "");
    }
}
