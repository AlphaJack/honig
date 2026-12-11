//! `sonic-rs`: SIMD JSON that decodes without a copy of the input.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Creates `body` decoded or `None`.
pub(crate) fn from_slice<T: DeserializeOwned>(body: &[u8]) -> Option<T> {
    let mut d = sonic_rs::Deserializer::from_slice(body);
    let v = T::deserialize(crate::integral::Ints(&mut d)).ok()?;
    d.end().ok().filter(|()| unicode_escapes_are_hex(body)).map(|()| v)
}

/// Returns whether each `\u` escape of `body` has four hex digits.
///
/// `sonic-rs` skips a member that the type does not declare without checking them: `serde_json` decodes the body again
/// and says where.
fn unicode_escapes_are_hex(body: &[u8]) -> bool {
    const ESCAPE: &[u8] = b"\\u";
    const HEX_DIGITS: usize = 4;
    // Most bodies have no backslash: one pass of `memchr` says so.
    memchr::memchr(b'\\', body).is_none()
        || memchr::memmem::find_iter(body, ESCAPE).all(|at| {
            let before = body.get(..=at).unwrap_or_default();
            // After an even run of backslashes, which escape each other, the `u` is text.
            let escaped = before.iter().rev().take_while(|b| **b == b'\\').count() % 2 == 1;
            let hex = body.get(at + ESCAPE.len()..).and_then(|rest| rest.get(..HEX_DIGITS));
            !escaped || hex.is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
        })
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
                    assert!(super::from_slice::<Node>(body.as_bytes()).is_some(), "{shape}");
                }
                assert!(super::from_slice::<Value>(deeper.as_bytes()).is_none());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[derive(Debug, Deserialize)]
    struct Customer {
        #[expect(dead_code, reason = "decoded only to see whether the body decodes")]
        name: String,
    }

    /// A `\u` escape without four hex digits is refused in a member that the type skips too. An escaped backslash
    /// before a `u` is text.
    #[test]
    fn a_unicode_escape_needs_four_hex_digits_in_a_skipped_member() {
        for body in
            [r#"{"card": "\u000,0", "name": "Ann"}"#, r#"{"card": "\\\uzz", "name": "Ann"}"#, r#"{"card": "\u12"#]
        {
            assert!(super::from_slice::<Customer>(body.as_bytes()).is_none(), "{body}");
        }
        for body in [r#"{"card": "\u00e9", "name": "Ann"}"#, r#"{"card": "\\u00zz", "name": "Ann"}"#] {
            assert!(super::from_slice::<Customer>(body.as_bytes()).is_some(), "{body}");
        }
    }
}
