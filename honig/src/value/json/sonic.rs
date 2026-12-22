//! `sonic-rs`: SIMD JSON that decodes without a copy of the input.

use serde::Serialize;

/// The deserializer of the engine over text.
pub(crate) type Engine<'de> = sonic_rs::Deserializer<sonic_rs::Read<'de>>;

/// The error of the engine.
pub(crate) type EngineError = sonic_rs::Error;

pub(crate) fn read<'de, R>(
    text: &'de str,
    whole: bool,
    f: impl FnOnce(&mut Engine<'de>) -> Result<R, EngineError>,
) -> Result<R, EngineError> {
    let mut d = sonic_rs::Deserializer::from_str(text);
    let v = f(&mut d)?;
    if whole { d.end().map(|()| v) } else { Ok(v) }
}

/// Returns `v` as JSON text.
pub(crate) fn to_string<T: Serialize + ?Sized>(v: &T) -> Result<String, String> {
    let rules = crate::value::finite::Rules { finite: false, raw: crate::value::newtype::SONIC_RAW_VALUE };
    sonic_rs::to_string(&crate::value::finite::With(v, rules)).map_err(|e| e.to_string())
}

pub(crate) fn to_writer<T: Serialize + ?Sized>(out: &mut Vec<u8>, v: &T, finite: bool) -> Result<(), String> {
    let rules = crate::value::finite::Rules { finite, raw: crate::value::newtype::SONIC_RAW_VALUE };
    sonic_rs::to_writer(out, &crate::value::finite::With(v, rules)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::Value;

    /// The deepest nesting `sonic-rs` decodes. One level more is an error.
    const DEPTH: usize = 254;

    /// A schema that refers to itself, as generated code has it: a struct that contains itself in an object and in a
    /// list.
    #[derive(Deserialize)]
    #[expect(dead_code, reason = "decoded for its depth")]
    struct Node {
        #[serde(default)]
        child: Option<Box<Self>>,
        #[serde(default)]
        children: Vec<Self>,
        #[serde(default)]
        extra: Option<Value>,
    }

    #[test]
    fn decodes_the_deepest_nesting_on_a_worker_sized_stack() {
        let objects = format!("{}{{}}{}", r#"{"child":"#.repeat(DEPTH - 1), "}".repeat(DEPTH - 1));
        let lists = format!("{}{{}}{}", r#"{"children":["#.repeat(DEPTH / 2 - 1), "]}".repeat(DEPTH / 2 - 1));
        let values = format!(r#"{{"extra":{}0{}}}"#, "[".repeat(DEPTH - 1), "]".repeat(DEPTH - 1));
        let deeper = format!("{}0{}", "[".repeat(DEPTH + 1), "]".repeat(DEPTH + 1));
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                for (shape, body) in [("objects", objects), ("lists", lists), ("values", values)] {
                    assert!(crate::value::json::from_str::<Node>(&body).is_ok(), "{shape}");
                }
                assert!(crate::value::json::from_str::<Value>(&deeper).is_err());
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
