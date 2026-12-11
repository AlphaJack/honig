//! The JSON engine behind `json_decode` and `json_encode`. It is `serde_json` or `sonic-rs` with the `simd` feature on
//! the targets that it has SIMD for. Where the decode of a body that fails stopped says where it is wrong. `serde_json`
//! decodes again a body that is not JSON: its words say what is wrong.

mod located;
#[cfg(not(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod plain;
#[cfg(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod sonic;

#[cfg(not(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64"))))]
use plain as imp;
#[cfg(all(feature = "simd", any(target_arch = "x86_64", target_arch = "aarch64")))]
use sonic as imp;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::ClientError;
use crate::path::Stop;

pub(crate) use imp::{from_slice, to_writer};

/// Returns whether `body`, a failed body cut short, fails to decode for another reason than its end. It decodes as the
/// decode that gave `stop` did: the engines disagree on a body cut short where a value is decoded from its own text.
pub(crate) fn fails_before_its_end<T: DeserializeOwned>(stop: &Stop, body: &[u8]) -> bool {
    if stop.checked { located::fails_before_its_end::<T>(body) } else { imp::fails_before_its_end::<T>(body) }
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
