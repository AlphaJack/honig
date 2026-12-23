//! JSON bodies and JSON values inside other bodies.

use std::cell::RefCell;

use serde::Deserialize;
use serde::Serialize;
use serde::de::{DeserializeOwned, Deserializer};
use serde_json::Value;

use crate::ClientError;
use crate::text::{DecodeError, DecodeSide};

/// Encodes a JSON body. A float that JSON cannot write (`NaN`, an infinity) is an error.
pub fn json_encode<T: Serialize>(v: &T) -> Result<Vec<u8>, ClientError> {
    encode(v, true)
}

/// Encodes a JSON body of a type that holds no float. It skips the check of [`json_encode`].
#[doc(hidden)]
pub fn json_encode_unchecked<T: Serialize>(v: &T) -> Result<Vec<u8>, ClientError> {
    encode(v, false)
}

fn encode<T: Serialize>(v: &T, finite: bool) -> Result<Vec<u8>, ClientError> {
    // Encode into the reusable buffer of this thread and then copy out exactly.
    // That is one allocation per body and not one per doubling of a growing `Vec`.
    JSON_BUF.with(|buf| match buf.try_borrow_mut() {
        Ok(mut b) => {
            b.clear();
            crate::value::json::to_writer(&mut b, v, finite).map_err(ClientError::Encode)?;
            // A large body leaves with the buffer itself (no copy); a small one
            // is copied out so the warm buffer stays for the next response.
            if b.len() > KEEP_BUFFER {
                return Ok(std::mem::take(&mut *b));
            }
            Ok(b.to_vec())
        }
        // Re-entered (a `Serialize` impl encoding JSON itself): no buffer to share.
        Err(_) => {
            let mut out = vec![];
            crate::value::json::to_writer(&mut out, v, finite).map(|()| out).map_err(ClientError::Encode)
        }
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
    let Value::Object(fields) = crate::value::json::to_value(part, true).map_err(|e| e.to_string())? else {
        return Err("a branch of `anyOf` is not an object".to_owned());
    };
    merge_objects(out, fields)
}

/// Adds `fields` to `out`. A branch stores only the members that it declares, so an object that both have, also one
/// inside a list, merges member by member.
fn merge_objects(
    out: &mut serde_json::Map<String, Value>,
    fields: serde_json::Map<String, Value>,
) -> Result<(), String> {
    for (k, v) in fields {
        match out.get_mut(&k) {
            Some(set) => merge_values(&k, set, v)?,
            None => {
                out.insert(k, v);
            }
        }
    }
    Ok(())
}

fn merge_values(property: &str, set: &mut Value, v: Value) -> Result<(), String> {
    match (&mut *set, v) {
        (Value::Object(set), Value::Object(v)) => merge_objects(set, v),
        (Value::Array(set), Value::Array(v)) if set.len() == v.len() => {
            set.iter_mut().zip(v).try_for_each(|(set, v)| merge_values(property, set, v))
        }
        (set, v) if same_value(set, &v) => Ok(()),
        _ => Err(format!("two branches of `anyOf` give `{property}` different values")),
    }
}

/// Decodes a JSON body: a response with its status, or a request.
///
/// # Errors
/// The body is no JSON text (broken syntax, an early end, invalid UTF-8), or its JSON does not fit `T`.
pub fn json_decode<T: DeserializeOwned, S: DecodeSide>(side: S, body: &[u8]) -> Result<T, S::Error> {
    // An empty body decodes as `null` (valid for Option and unit types).
    let body = if body.iter().all(u8::is_ascii_whitespace) { b"null".as_slice() } else { body };
    // Tracking the pointer allocates per key. That doubles the cost of a large body. So only a body that fails
    // to decode is decoded again with tracking to say where.
    if let Some(value) = crate::text::utf8(body).and_then(crate::value::json::fits) {
        return Ok(value);
    }
    let value = crate::value::json::reread(body, |de| {
        crate::value::path::deserialize(crate::value::integral::Ints(&mut *de, body))
            .and_then(|v| crate::value::json::end(de, body).map(|()| v).map_err(|e| (String::new(), e)))
    });
    value.map_err(|(pointer, e)| {
        let message = crate::value::json::without_position(&e);
        let error = if e.is_syntax() || e.is_eof() { DecodeError::malformed } else { DecodeError::invalid };
        side.fail(error(body, message).at(pointer))
    })
}

/// Decodes a `const`: only `want` or a string that spells a number or bool `want`.
/// Errors: any other value.
pub fn expect_const<'de, D: Deserializer<'de>>(d: D, want: &Value) -> Result<(), D::Error> {
    let got = d.deserialize_newtype_struct(crate::value::newtype::CONST, Arrived)?;
    let spelt = match (&got, want) {
        (Value::String(s), Value::Bool(b)) => s == if *b { "true" } else { "false" },
        (Value::String(s), Value::Number(n)) => {
            s.trim() == s && crate::value::json::from_str::<serde_json::Number>(s).is_ok_and(|x| x == *n)
        }
        _ => false,
    };
    if same_value(&got, want) || spelt {
        Ok(())
    } else {
        Err(crate::violation::fail(crate::Keyword::Const, Mismatch { want, got: &got }))
    }
}

/// Builds the value of a `const` as it arrives: the text of a parameter, a form field or an XML leaf as sent, any other
/// value as it decodes. So the text `true` stays the string that a `const: 'true'` wants.
struct Arrived;

impl<'de> serde::de::Visitor<'de> for Arrived {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a value")
    }
    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        Value::deserialize(d)
    }
    fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Value, E> {
        Ok(Value::String(s.to_owned()))
    }
    fn visit_string<E: serde::de::Error>(self, s: String) -> Result<Value, E> {
        Ok(Value::String(s))
    }
    fn visit_bool<E: serde::de::Error>(self, b: bool) -> Result<Value, E> {
        Ok(Value::Bool(b))
    }
    fn visit_i64<E: serde::de::Error>(self, n: i64) -> Result<Value, E> {
        Ok(Value::from(n))
    }
    fn visit_u64<E: serde::de::Error>(self, n: u64) -> Result<Value, E> {
        Ok(Value::from(n))
    }
    fn visit_f64<E: serde::de::Error>(self, n: f64) -> Result<Value, E> {
        Ok(Value::from(n))
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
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
pub fn json_text<T: DeserializeOwned>(text: &str) -> Result<T, impl std::fmt::Display> {
    crate::value::json::from_str(text)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Text that a decoder lends, as the decoder of a parameter does, is the text that a string `const` wants.
    #[test]
    fn lent_text_is_a_string_const() {
        let lent = serde::de::value::StrDeserializer::<serde::de::value::Error>::new("chair");
        assert!(super::expect_const(lent, &json!("chair")).is_ok());
    }

    /// A `const` of a number accepts the number or text that spells it. Other text is refused.
    #[test]
    fn a_number_const_takes_its_spelling() {
        assert!(super::expect_const(Value::from("5"), &json!(5)).is_ok());
        assert!(super::expect_const(Value::from("6"), &json!(5)).is_err());
        assert!(super::expect_const(Value::from(" 5"), &json!(5)).is_err());
    }

    /// Wire text `true` is the string that `const: 'true'` wants, `42` the string of `const: '42'`. A JSON `true` is the
    /// boolean and is refused.
    #[test]
    fn text_is_the_string_that_a_string_const_wants() {
        let text =
            |s: &str, want: Value| super::expect_const(crate::value::convert::Convert(Value::from(s)), &want).is_ok();
        assert!(text("true", json!("true")));
        assert!(text("42", json!("42")));
        assert!(!text("false", json!("true")));
        assert!(text("true", json!(true)), "a boolean const still takes its text");
        let json =
            |body: &str| super::expect_const(&mut serde_json::Deserializer::from_str(body), &json!("true")).is_ok();
        assert!(json(r#""true""#));
        assert!(!json("true"));
    }

    /// A `const` compares numbers by value, `-2` with `-2.0`, and objects whatever the order of their members.
    #[test]
    fn a_const_compares_as_json_schema_does() {
        assert!(super::expect_const(json!(-2.0), &json!(-2)).is_ok());
        assert!(super::expect_const(json!(3), &json!(3.5)).is_err());
        assert!(super::expect_const(json!({"b": 1, "a": 2}), &json!({"a": 2, "b": 1})).is_ok());
        assert!(super::expect_const(json!("a"), &json!(["a"])).is_err());
        assert!(super::expect_const(Value::Null, &Value::Null).is_ok());
        assert!(super::expect_const(json!(u64::MAX), &json!(u64::MAX)).is_ok());
        assert!(super::expect_const(json!(u64::MAX), &json!(u64::MAX - 1)).is_err());
    }

    /// A deserializer that ignores the newtype hands a scalar straight to the visitor. It is still that scalar.
    #[test]
    fn a_const_takes_a_scalar_without_its_newtype() {
        use serde::de::IntoDeserializer;
        type E = serde::de::value::Error;
        assert!(super::expect_const(IntoDeserializer::<E>::into_deserializer(true), &json!(true)).is_ok());
        assert!(super::expect_const(IntoDeserializer::<E>::into_deserializer(-3_i64), &json!(-3)).is_ok());
        assert!(super::expect_const(IntoDeserializer::<E>::into_deserializer(7_u64), &json!(7)).is_ok());
        assert!(super::expect_const(IntoDeserializer::<E>::into_deserializer(1.5_f64), &json!(1.5)).is_ok());
    }

    /// The error of a value that is not its `const` names both.
    #[test]
    fn a_const_error_names_the_values() {
        let e = super::expect_const(json!(3), &json!(5)).unwrap_err();
        assert_eq!(e.to_string(), "expected 5, found 3");
    }

    /// A body is UTF-8 (RFC 8259 section 8.1), the strings that its type does not decode included.
    #[test]
    fn a_body_that_is_not_utf8_is_refused_whatever_decodes_it() {
        #[derive(Debug, serde::Deserialize)]
        struct Stock {
            jars: u32,
        }
        let decode = |body: &[u8]| super::json_decode::<Stock, _>(None, body);
        assert!(decode(b"{\"jars\": 3, \"note\": \"spruce\"}").is_ok_and(|stock| stock.jars == 3));
        let e = decode(b"{\"jars\": 3, \"note\": \"spr\xffce\"}").unwrap_err();
        assert!(e.to_string().contains("invalid unicode code point"), "{e}");
    }

    /// A body larger than `KEEP_BUFFER` leaves with the buffer of the thread. A body of that size or smaller is copied
    /// out and leaves the buffer warm.
    #[test]
    fn only_a_large_body_takes_the_buffer() {
        let capacity_after = |len: usize| {
            let body = super::json_encode_unchecked(&"a".repeat(len - 2)).unwrap();
            assert_eq!(body.len(), len);
            super::JSON_BUF.with(|b| b.borrow().capacity())
        };
        assert_ne!(capacity_after(super::KEEP_BUFFER), 0);
        assert_eq!(capacity_after(super::KEEP_BUFFER + 1), 0);
    }
}
