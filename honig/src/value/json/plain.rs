//! `serde_json`.

use serde::Serialize;

/// The deserializer of the engine over text.
pub(crate) type Engine<'de> = serde_json::Deserializer<serde_json::de::StrRead<'de>>;

/// The error of the engine.
pub(crate) type EngineError = serde_json::Error;

pub(crate) fn read<'de, R>(
    text: &'de str,
    whole: bool,
    f: impl FnOnce(&mut Engine<'de>) -> Result<R, EngineError>,
) -> Result<R, EngineError> {
    let mut d = serde_json::Deserializer::from_str(text);
    let v = f(&mut d)?;
    if whole { d.end().map(|()| v) } else { Ok(v) }
}

/// Returns `v` as JSON text.
pub(crate) fn to_string<T: Serialize + ?Sized>(v: &T) -> Result<String, String> {
    serde_json::to_string(v).map_err(|e| e.to_string())
}

pub(crate) fn to_writer<T: Serialize + ?Sized>(out: &mut Vec<u8>, v: &T, finite: bool) -> Result<(), String> {
    let written = if finite {
        serde_json::to_writer(out, &crate::value::finite::Finite(v))
    } else {
        serde_json::to_writer(out, v)
    };
    written.map_err(|e| e.to_string())
}
