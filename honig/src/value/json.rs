//! The one place that parses and writes JSON text, with the engine that the `simd` feature picks. A value that fails to
//! decode is decoded again by `serde_json` ([`reread`]). That says where.

#[cfg(all(
    feature = "simd",
    any(target_arch = "aarch64", all(target_arch = "x86_64", target_feature = "avx2", target_feature = "pclmulqdq"))
))]
#[path = "json/sonic.rs"]
mod imp;
#[cfg(not(all(
    feature = "simd",
    any(target_arch = "aarch64", all(target_arch = "x86_64", target_feature = "avx2", target_feature = "pclmulqdq"))
)))]
#[path = "json/plain.rs"]
mod imp;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

// Every engine has these two:
//
// - `read` returns what `f` decodes from a deserializer over `text`. With `whole`, nothing but whitespace may follow.
//   Its error is that of the engine, which builds no message until it is shown.
// - `to_writer` appends `v` as JSON text to `out`. With `finite`, a float JSON cannot write is an error.
pub(crate) use imp::{Engine, EngineError, read, to_writer};

/// Ends the [`reread`] of `text` by `d`.
/// Errors: something follows the value, or a string that `d` skipped is not UTF-8.
pub(crate) fn end<'de>(
    d: &mut serde_json::Deserializer<serde_json::de::SliceRead<'de>>,
    text: &'de [u8],
) -> Result<(), serde_json::Error> {
    d.end()?;
    serde_json::from_slice::<&RawValue>(text).map(drop)
}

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
pub(crate) fn fits<'de, T: Deserialize<'de>>(text: &'de str) -> Option<T> {
    read(text, true, |d| T::deserialize(crate::value::integral::Ints(d, text.as_bytes()))).ok()
}

/// Creates `text` decoded, as [`from_slice`] does.
/// Errors: as [`from_slice`].
pub(crate) fn from_str<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, serde_json::Error> {
    fits(text).map_or_else(|| refused(text.as_bytes()), Ok)
}

/// Creates `text` decoded, as [`fits`] does.
/// Errors: the text is no JSON, or its JSON does not fit `T`, as [`reread`] says: its message quotes none of the text.
pub(crate) fn from_slice<'de, T: Deserialize<'de>>(text: &'de [u8]) -> Result<T, serde_json::Error> {
    // No engine checks the strings that it skips or lends as written.
    simdutf8::basic::from_utf8(text).ok().and_then(fits).map_or_else(|| refused(text), Ok)
}

/// Returns the [`reread`] of a whole `text` that did not decode.
/// Errors: `text` does not decode.
fn refused<'de, T: Deserialize<'de>>(text: &'de [u8]) -> Result<T, serde_json::Error> {
    reread(text, |d| {
        let v = T::deserialize(crate::value::integral::Ints(&mut *d, text))?;
        end(d, text).map(|()| v)
    })
}

/// The bytes reserved for JSON text before it is written, as `serde_json::to_string` reserves.
const ENCODED_CAPACITY: usize = 128;

/// Returns `v` as JSON text, as `to_writer` writes it.
/// Errors: `v` does not encode.
pub(crate) fn to_vec<T: Serialize + ?Sized>(v: &T, finite: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(ENCODED_CAPACITY);
    to_writer(&mut out, v, finite).map(|()| out)
}

/// Returns `v` as JSON text.
/// Errors: `v` does not encode.
pub fn to_string<T: Serialize + ?Sized>(v: &T) -> Result<String, String> {
    imp::to_string(v)
}

/// Returns `v` as a JSON value. With `finite`, a float JSON cannot write is an error.
/// Errors: `v` does not encode.
pub(crate) fn to_value<T: Serialize + ?Sized>(v: &T, finite: bool) -> Result<Value, serde_json::Error> {
    if finite { serde_json::to_value(crate::value::finite::Finite(v)) } else { serde_json::to_value(v) }
}

/// Returns the message of a JSON error without the ` at line N column M` that `serde_json` appends. A pointer says where.
pub(crate) fn without_position(e: &serde_json::Error) -> String {
    let message = e.to_string();
    let at = format!(" at line {} column {}", e.line(), e.column());
    message.strip_suffix(&at).map_or_else(|| message.clone(), str::to_owned)
}

/// Returns `T` decoded from a JSON value.
/// Errors: the value does not fit `T`.
pub(crate) fn from_value<T: DeserializeOwned>(v: Value) -> Result<T, serde_json::Error> {
    serde_json::from_value(v)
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
