//! `sonic-rs`: SIMD JSON that decodes without a copy of the input.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::path::Stop;

/// Decodes `body`. A failure gives where the decode stopped and the message, without its position. `serde_json` decodes
/// again a body that is not JSON: its words say what is wrong.
pub(crate) fn from_slice<T: DeserializeOwned>(body: &[u8]) -> Result<T, (Stop, String)> {
    let e = match decode(body) {
        Ok(value) => return Ok(value),
        Err(e) => e,
    };
    // `sonic-rs` skips what a type does not declare without checking it, and decodes `0` from `02`: a value it refuses
    // is the error only in a body that is JSON.
    if !e.is_unmatched_type() || sonic_rs::from_slice::<sonic_rs::Value>(body).is_err() {
        return super::located::located(body);
    }
    crate::path::forget_nested();
    // `sonic-rs` follows the message with its position and a piece of the body.
    let message = e.to_string();
    let position = format!(" at line {} column {}", e.line(), e.column());
    let message = message.split_once(&position).map_or(message.as_str(), |(before, _)| before);
    Err((Stop { read: read(body, e.offset()), in_value: true, ended: false, checked: false }, message.to_owned()))
}

/// Returns whether `body` fails to decode for a value, not for its end.
pub(crate) fn fails_before_its_end<T: DeserializeOwned>(body: &[u8]) -> bool {
    decode::<T>(body).is_err_and(|e| e.is_unmatched_type())
}

fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, sonic_rs::Error> {
    let mut d = sonic_rs::Deserializer::from_slice(body);
    let value = T::deserialize(crate::integral::Ints(&mut d))?;
    d.end()?;
    Ok(value)
}

/// Returns how many bytes of `body` the decode read when it stopped at `offset`, the last byte read, as `serde_json`
/// counts them. `sonic-rs` reads the `:` after a key before the key is decoded: a failure there is in the key. It
/// reads the `,` after a value before an error of that value gets its position.
fn read(body: &[u8], offset: usize) -> usize {
    let read = body.get(..=offset).unwrap_or(body);
    match read.iter().rposition(|b| !b.is_ascii_whitespace()) {
        Some(last) if matches!(read.get(last), Some(b':' | b',')) => last,
        _ => read.len(),
    }
}

/// Returns `v` appended to `out`. Wrap it in [`crate::finite::Finite`] to refuse a float JSON cannot write.
pub(crate) fn to_writer<T: Serialize>(out: &mut Vec<u8>, v: &T) -> Result<(), String> {
    sonic_rs::to_writer(out, v).map_err(|e| e.to_string())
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
                    assert!(super::from_slice::<Node>(body.as_bytes()).is_ok(), "{shape}");
                }
                assert!(super::from_slice::<Value>(deeper.as_bytes()).is_err());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[derive(Debug, Deserialize)]
    struct Badge {
        #[expect(dead_code, reason = "decoded only to see the error")]
        holders: Vec<String>,
    }

    /// A body that is not JSON gets its syntax error, even where `sonic-rs` skips the part that is wrong or refuses a
    /// number that JSON does not allow as a value.
    #[test]
    fn a_body_that_is_not_json_fails_for_its_syntax() {
        for (body, error) in [(r#"{"card": "\u000,0"}"#, "invalid escape"), (r#"{"holders": [02]}"#, "invalid number")]
        {
            let (_, message) = super::from_slice::<Badge>(body.as_bytes()).unwrap_err();
            assert_eq!(message, error, "{body}");
        }
    }
}
