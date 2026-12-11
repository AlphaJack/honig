//! `serde_json` with where it stopped: the decode that a body which is not JSON gets on every target.

use serde::de::DeserializeOwned;

use crate::path::Stop;

/// Decodes `body` with `serde_json`. A failure gives where the decode stopped and the message, without its position.
pub(super) fn located<T: DeserializeOwned>(body: &[u8]) -> Result<T, (Stop, String)> {
    crate::path::forget_nested();
    let mut d = serde_json::Deserializer::from_slice(body);
    let decoded = T::deserialize(crate::integral::Ints(&mut d)).and_then(|value| d.end().map(|()| value));
    decoded.map_err(|e| {
        // `serde_json` says where it stopped as a line and a column of bytes.
        let lines = body.split_inclusive(|b| *b == b'\n').take(e.line().saturating_sub(1));
        let read = lines.map(<[u8]>::len).sum::<usize>() + e.column();
        (Stop { read, in_value: e.is_data(), ended: e.is_eof() }, crate::text::without_position(&e))
    })
}
