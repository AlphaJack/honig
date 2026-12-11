//! `serde_json`.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::path::Stop;

/// Decodes `body`. A failure gives where the decode stopped and the message, without its position.
pub(crate) fn from_slice<T: DeserializeOwned>(body: &[u8]) -> Result<T, (Stop, String)> {
    super::located::located(body)
}

/// Returns whether `body` fails to decode for another reason than its end.
pub(crate) fn fails_before_its_end<T: DeserializeOwned>(body: &[u8]) -> bool {
    super::located::located::<T>(body).is_err_and(|(stop, _)| !stop.ended)
}

/// Returns `v` appended to `out`. Wrap it in [`crate::finite::Finite`] to refuse a float JSON cannot write.
pub(crate) fn to_writer<T: Serialize>(out: &mut Vec<u8>, v: &T) -> Result<(), String> {
    serde_json::to_writer(out, v).map_err(|e| e.to_string())
}
