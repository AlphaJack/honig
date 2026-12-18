//! The one place that parses and writes JSON text. The engine is `serde_json`, or `sonic-rs` with the `simd` feature on
//! the targets that it has SIMD for. A value that fails to decode is decoded again by `serde_json` ([`reread`]). That
//! says where.

#[cfg(not(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod plain;
#[cfg(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod sonic;

#[cfg(not(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64"))))]
use plain as imp;
#[cfg(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64")))]
use sonic as imp;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ClientError;

pub(crate) use imp::{Engine, EngineError, read, to_writer};

/// Returns what `f` reads from `serde_json` over `text`, to say where and why a value that failed to decode fails.
/// Errors: `f` fails.
pub(crate) fn reread<'de, R, E>(
    text: &'de [u8],
    f: impl FnOnce(&mut serde_json::Deserializer<serde_json::de::SliceRead<'de>>) -> Result<R, E>,
) -> Result<R, E> {
    f(&mut serde_json::Deserializer::from_slice(text))
}

/// Returns `text` decoded, `None` when it does not fit `T`. Integral floats are integers, as JSON Schema says. It builds
/// no error message.
pub(crate) fn fits<'de, T: Deserialize<'de>>(text: &'de [u8]) -> Option<T> {
    read(text, true, |d| T::deserialize(crate::integral::Ints(d))).ok()
}

/// Creates `text` decoded, as [`fits`] does.
/// Errors: the text is no JSON, or its JSON does not fit `T`, as [`reread`] says: its message quotes none of the text.
pub(crate) fn from_slice<'de, T: Deserialize<'de>>(text: &'de [u8]) -> Result<T, serde_json::Error> {
    fits(text).map_or_else(
        || {
            reread(text, |d| {
                let v = T::deserialize(crate::integral::Ints(&mut *d))?;
                d.end().map(|()| v)
            })
        },
        Ok,
    )
}

/// The bytes reserved for JSON text before it is written, as `serde_json::to_string` reserves.
const ENCODED_CAPACITY: usize = 128;

/// Returns `v` as JSON text. With `finite`, a float JSON cannot write is an error.
/// Errors: `v` does not encode.
pub(crate) fn to_vec<T: Serialize + ?Sized>(v: &T, finite: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(ENCODED_CAPACITY);
    to_writer(&mut out, v, finite).map(|()| out)
}

/// Returns `v` as JSON text.
/// Errors: `v` does not encode.
pub fn to_string<T: Serialize + ?Sized>(v: &T) -> Result<String, String> {
    to_vec(v, false).and_then(|out| String::from_utf8(out).map_err(|e| e.to_string()))
}

/// Returns the text that a value of a format writes: what its length and `pattern` are checked on.
pub fn format_text<T: Serialize + ?Sized>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        _ => String::new(),
    }
}

/// Writes a value as compact JSON: the body of a response in the `Display` of its error.
#[derive(Debug)]
pub struct JsonText<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + ?Sized> std::fmt::Display for JsonText<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match to_string(self.0) {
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
    /// The text of a format is the string a value writes. A value that writes no string has none.
    #[test]
    fn the_text_of_a_format_is_its_string() {
        assert_eq!(super::format_text("2024-06-19"), "2024-06-19");
        assert_eq!(super::format_text(&5), "");
    }
}
