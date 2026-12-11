//! JSON bodies and JSON values inside other bodies.

use std::cell::RefCell;

use serde::Deserialize;
use serde::Serialize;
use serde::de::{DeserializeOwned, Deserializer};
use serde_json::Value;

use crate::ClientError;

/// Encodes a JSON body. A float that JSON cannot write (`NaN`, an infinity) is an error.
pub fn json_encode<T: Serialize>(v: &T) -> Result<Vec<u8>, ClientError> {
    encode(&crate::finite::Finite(v))
}

/// Encodes a JSON body of a type that holds no float. It skips the check of [`json_encode`].
#[doc(hidden)]
pub fn json_encode_unchecked<T: Serialize>(v: &T) -> Result<Vec<u8>, ClientError> {
    encode(v)
}

fn encode<T: Serialize>(v: &T) -> Result<Vec<u8>, ClientError> {
    // Encode into the reusable buffer of this thread and then copy out exactly.
    // That is one allocation per body and not one per doubling of a growing `Vec`.
    JSON_BUF.with(|buf| match buf.try_borrow_mut() {
        Ok(mut b) => {
            b.clear();
            crate::json::to_writer(&mut b, v).map_err(ClientError::Encode)?;
            // A large body leaves with the buffer itself (no copy); a small one
            // is copied out so the warm buffer stays for the next response.
            if b.len() > KEEP_BUFFER {
                return Ok(std::mem::take(&mut *b));
            }
            Ok(b.to_vec())
        }
        // Re-entered (a `Serialize` impl encoding JSON itself): no buffer to share.
        Err(_) => serde_json::to_vec(v).map_err(|e| ClientError::Encode(e.to_string())),
    })
}

thread_local! {
    static JSON_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// An encoded body larger than this leaves with its buffer; a smaller one is copied out so the buffer stays warm.
const KEEP_BUFFER: usize = 1 << 16;

/// Adds the properties of `part`, the value of one branch of an `anyOf` struct, to `out`.
///
/// # Errors
/// `part` is no object, or gives a property of `out` another value.
pub fn merge_branch<T: Serialize>(out: &mut serde_json::Map<String, Value>, part: &T) -> Result<(), String> {
    let Value::Object(fields) = serde_json::to_value(crate::finite::Finite(part)).map_err(|e| e.to_string())? else {
        return Err("a branch of `anyOf` is not an object".to_owned());
    };
    for (k, v) in fields {
        match out.get(&k) {
            Some(set) if *set != v => return Err(format!("two branches of `anyOf` give `{k}` different values")),
            _ => {
                out.insert(k, v);
            }
        }
    }
    Ok(())
}

/// Decodes a JSON body of a response with this status.
pub fn json_decode<T: DeserializeOwned>(status: Option<u16>, body: &[u8]) -> Result<T, ClientError> {
    // An empty body decodes as `null` (valid for Option and unit types).
    let body = if body.iter().all(u8::is_ascii_whitespace) { b"null".as_slice() } else { body };
    // Tracking the pointer while decoding slows every body down. A failure finds it from how far the decode read.
    crate::json::from_slice(body).map_err(|(stop, message)| {
        let pointer = crate::path::at(body, &stop, |before| crate::json::fails_before_its_end::<T>(&stop, before));
        crate::text::decode_err_at(status, body, message, pointer)
    })
}

/// Decodes a `const`: only `want` or a string that spells a number or bool `want`.
/// Errors: any other value.
pub fn expect_const<'de, D: Deserializer<'de>>(d: D, want: &Value) -> Result<(), D::Error> {
    let got = Value::deserialize(d)?;
    let spelt = match (&got, want) {
        (Value::String(s), Value::Bool(b)) => s == if *b { "true" } else { "false" },
        (Value::String(s), Value::Number(n)) => {
            s.trim() == s && serde_json::from_slice::<serde_json::Number>(s.as_bytes()).is_ok_and(|x| x == *n)
        }
        _ => false,
    };
    if same_value(&got, want) || spelt {
        Ok(())
    } else {
        Err(crate::violation::fail(crate::Keyword::Const, Mismatch { want, got: &got }))
    }
}

/// Is `got` the value `want` as JSON Schema compares them? Scalars compare as they are; only lists and objects need
/// the canonical text of [`crate::checks::json_equal`].
fn same_value(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        // `-2` is `-2.0`: numbers compare by value, integers exactly.
        (Value::Number(a), Value::Number(b)) => match (a.as_i64(), b.as_i64(), a.as_u64(), b.as_u64()) {
            (Some(x), Some(y), _, _) => x == y,
            (_, _, Some(x), Some(y)) => x == y,
            _ => crate::checks::json_equal(got, want),
        },
        (Value::Array(_) | Value::Object(_), _) => crate::checks::json_equal(got, want),
        _ => false,
    }
}

/// The message of a value that is not its `const`, written only when it is used: a check that asks whether a value
/// matches drops it unread.
struct Mismatch<'a> {
    want: &'a Value,
    got: &'a Value,
}

impl std::fmt::Display for Mismatch<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "expected {}, found {}", self.want, self.got)
    }
}

/// Returns a value carried as JSON text inside a string (`contentMediaType: application/json`).
/// Errors: the text is not JSON of type `T`.
pub fn json_text<T: DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
    serde_json::from_slice(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Deserialize;
    use serde_json::{Value, json};

    #[derive(Deserialize)]
    #[expect(dead_code, reason = "decoded for where it fails")]
    struct Order {
        buyer: Buyer,
        lines: Vec<Line>,
        #[serde(default, deserialize_with = "few")]
        notes: BTreeMap<String, u8>,
        #[serde(deserialize_with = "positive")]
        priority: u8,
    }

    #[derive(Deserialize)]
    #[expect(dead_code, reason = "decoded for where it fails")]
    struct Buyer {
        name: String,
        postcode: Option<String>,
    }

    #[derive(Deserialize)]
    #[expect(dead_code, reason = "decoded for where it fails")]
    struct Line {
        #[serde(deserialize_with = "filled")]
        sku: String,
        #[serde(deserialize_with = "positive")]
        quantity: u8,
        price: Price,
        #[serde(deserialize_with = "few")]
        tags: Vec<Tag>,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    #[expect(dead_code, reason = "decoded for where it fails")]
    enum Tag {
        Text(#[serde(deserialize_with = "filled")] String),
        Detail {},
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    #[expect(dead_code, reason = "decoded for where it fails")]
    struct Price {
        cents: u32,
        #[serde(deserialize_with = "euro")]
        currency: String,
    }

    fn euro<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        let text = String::deserialize(d)?;
        if text == "EUR" { Ok(text) } else { Err(serde::de::Error::custom("must be EUR")) }
    }

    fn filled<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        let text = String::deserialize(d)?;
        if text.is_empty() { Err(serde::de::Error::custom("must not be empty")) } else { Ok(text) }
    }

    fn positive<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
        let n = u8::deserialize(d)?;
        if n == 0 { Err(serde::de::Error::custom("must be at least 1")) } else { Ok(n) }
    }

    fn few<'de, D: serde::Deserializer<'de>, T: Deserialize<'de> + IntoIterator>(d: D) -> Result<T, D::Error>
    where
        for<'a> &'a T: IntoIterator,
    {
        let items = T::deserialize(d)?;
        if (&items).into_iter().count() > 2 {
            Err(serde::de::Error::custom("must not have more than 2"))
        } else {
            Ok(items)
        }
    }

    const ORDER: &str = r#"{"buyer":{"name":"Anne","postcode":"10115"},"lines":[{"sku":"A-1","quantity":2,"price":{"cents":1950,"currency":"EUR"},"tags":["g",{}]},{"sku":"B-2","quantity":1,"price":{"cents":5,"currency":"EUR"},"tags":[]}],"notes":{"a/b~c\"d":1,"e":2},"priority":3}"#;

    thread_local! {
        static DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[derive(Deserialize)]
    #[expect(dead_code, reason = "decoded for how often it is")]
    struct Parcel {
        #[serde(deserialize_with = "counted")]
        weight: u8,
        label: String,
    }

    fn counted<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
        DECODES.set(DECODES.get() + 1);
        u8::deserialize(d)
    }

    /// A body with a value of the wrong type is decoded once: where the decode stopped says where the value is.
    #[test]
    fn a_wrong_type_decodes_the_body_once() {
        let refused = super::json_decode::<Parcel>(None, br#"{"weight":2,"label":5}"#);
        assert!(matches!(refused, Err(crate::ClientError::Decode { pointer, .. }) if pointer == "/label"));
        assert_eq!(DECODES.get(), 1);
    }

    /// Returns the pointer and the message that the tracker gives while decoding, `None` when `body` decodes.
    fn tracked(body: &[u8]) -> Option<(String, String)> {
        let mut d = serde_json::Deserializer::from_slice(body);
        crate::path::deserialize::<_, Order>(crate::integral::Ints(&mut d))
            .and_then(|_| d.end().map_err(|e| (String::new(), e)))
            .err()
            .map(|(pointer, e)| (pointer, crate::text::without_value(crate::text::without_position(&e))))
    }

    /// Returns the pointer and the message that [`super::json_decode`] gives, `None` when `body` decodes.
    fn found(body: &[u8]) -> Option<(String, String)> {
        match super::json_decode::<Order>(None, body) {
            Ok(_) => None,
            Err(crate::ClientError::Decode { pointer, message, .. }) => Some((pointer, message)),
            Err(e) => Some((String::new(), format!("not a decode error: {e}"))),
        }
    }

    /// A failed decode points where the tracker points and says what it says, without the tracker: with each byte of a
    /// body removed, replaced by each byte that JSON gives a meaning, or preceded by it, and with the body cut short at
    /// each byte. Compact and pretty.
    #[test]
    fn a_failure_points_where_the_tracker_does() {
        let changes = [
            (r#""sku":"B-2""#, r#""sku":5"#),
            (r#""quantity":1"#, r#""quantity":300"#),
            (r#""quantity":1"#, r#""quantity":"1""#),
            (r#""quantity":1"#, r#""quantity":tru"#),
            (r#""quantity":1,"#, ""),
            (r#""name":"Anne","#, ""),
            (r#""cents":5,"#, ""),
            (r#","priority":3"#, ""),
            (r#""currency":"EUR"}"#, r#""currency":"GBP"}"#),
            (r#""currency":"EUR"},"tags":[]"#, r#""currency":"GBP"},"tags":[]"#),
            (r#""cents":5"#, r#""cent":5"#),
            (r#""cents":5"#, r#""cents":5,"cents":6"#),
            (r#""tags":[]"#, r#""tags":[1]"#),
            (r#""tags":[]"#, r#""tags":[""]"#),
            (r#""tags":[]"#, r#""tags":["a",""]"#),
            (r#""tags":[]"#, r#""tags":["a","b","c"]"#),
            (r#""tags":[]"#, r#""tags":[{},{},{}]"#),
            (r#""tags":["g",{}]"#, r#""tags":["g",{},{}]"#),
            (r#""tags":[]"#, r#""tags":"gift""#),
            (r#""name":"Anne""#, r#""name":null"#),
            (r#""postcode":"10115""#, r#""postcode":10115"#),
            (r#""e":2"#, r#""e":"two""#),
            (r#""e":2"#, r#""e":2,"f":3"#),
            (r#""e":2"#, r#""e":2,"f":{}"#),
            (r#""lines":["#, r#""lines":{"#),
            (r#""buyer":{"#, r#""buyer":[{"#),
            (r#""priority":3"#, r#""priority":3,"lines":[]"#),
        ];
        let pretty = |text: &str| serde_json::to_string_pretty(&serde_json::from_str::<Value>(text).ok()?).ok();
        let mut bodies: Vec<Vec<u8>> = vec![];
        for (from, to) in changes {
            let body = ORDER.replacen(from, to, 1);
            assert_ne!(body, ORDER, "{from}");
            bodies.extend(pretty(&body).map(String::into_bytes));
            bodies.push(body.into_bytes());
        }
        for text in [Some(ORDER.to_owned()), pretty(ORDER)].into_iter().flatten() {
            let bytes = text.as_bytes();
            for at in 0..=bytes.len() {
                let (before, after) = bytes.split_at_checked(at).unwrap_or_default();
                let rest = after.get(1..).unwrap_or_default();
                bodies.extend([before.to_vec(), [before, rest].concat()]);
                for byte in *br#"{}[],:"0-x "# {
                    bodies.extend([[before, &[byte], rest].concat(), [before, &[byte], after].concat()]);
                }
            }
        }
        // A number cut by the end of the body, in a member that no type declares.
        bodies.extend([br#"{"size": 1."#.to_vec(), br#"{"size": 1e"#.to_vec(), br#"{"size": 1e+"#.to_vec()]);
        bodies.retain(|body| !body.iter().all(u8::is_ascii_whitespace));
        let mut mismatches = vec![];
        for body in &bodies {
            if found(body) != tracked(body) {
                let text = String::from_utf8_lossy(body);
                mismatches.push(format!("{text:?}\n  found {:?}\n  tracked {:?}", found(body), tracked(body)));
            }
        }
        assert_eq!(found(ORDER.as_bytes()), None);
        assert!(mismatches.is_empty(), "{} mismatches\n{}", mismatches.len(), mismatches.join("\n"));
    }

    /// A `const` of a number accepts the number or text that spells it. Other text is refused.
    #[test]
    fn a_number_const_takes_its_spelling() {
        assert!(super::expect_const(Value::from("5"), &json!(5)).is_ok());
        assert!(super::expect_const(Value::from("6"), &json!(5)).is_err());
        assert!(super::expect_const(Value::from(" 5"), &json!(5)).is_err());
    }

    /// A `const` compares numbers by value, `-2` with `-2.0`, and objects whatever the order of their members.
    #[test]
    fn a_const_compares_as_json_schema_does() {
        assert!(super::expect_const(json!(-2.0), &json!(-2)).is_ok());
        assert!(super::expect_const(json!(3), &json!(3.5)).is_err());
        assert!(super::expect_const(json!({"b": 1, "a": 2}), &json!({"a": 2, "b": 1})).is_ok());
        assert!(super::expect_const(json!("a"), &json!(["a"])).is_err());
    }
}
