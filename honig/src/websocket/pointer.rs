//! The value at a JSON pointer (RFC 6901) in JSON text, every other value skipped.

use std::borrow::Cow;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// Returns the value at the JSON pointer `at` in `text`, every other value skipped. Integral floats are integers.
/// `None`: there is none, or `text` is no JSON.
pub(super) fn pointer(text: &[u8], at: &str) -> Option<Value> {
    crate::value::json::read(crate::text::utf8(text)?, true, |d| {
        At(at).deserialize(crate::value::integral::Ints(d, text))
    })
    .ok()
    .flatten()
}

/// Returns a reference token with its `~1` and `~0` unescaped.
pub(super) fn unescape(token: &str) -> Cow<'_, str> {
    if token.contains('~') { token.replace("~1", "/").replace("~0", "~").into() } else { token.into() }
}

/// The value at a JSON pointer, decoded as a `Value` while every other value is skipped. `None`: the value has no such
/// member or element.
struct At<'a>(&'a str);

impl<'de> DeserializeSeed<'de> for At<'_> {
    type Value = Option<Value>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Option<Value>, D::Error> {
        let Some(rest) = self.0.strip_prefix('/') else { return Value::deserialize(d).map(Some) };
        let (token, rest) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
        d.deserialize_any(Step { token, rest })
    }
}

/// One reference token of a pointer and the pointer after it.
struct Step<'a> {
    token: &'a str,
    rest: &'a str,
}

impl<'de> Visitor<'de> for Step<'_> {
    type Value = Option<Value>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object or an array")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<Value>, A::Error> {
        let mut found = None;
        while let Some(at_token) = map.next_key_seed(Token(self.token))? {
            if at_token && found.is_none() {
                found = map.next_value_seed(At(self.rest))?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(found)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<Value>, A::Error> {
        let index = self.token.parse::<usize>().ok().filter(|_| crate::json_pointer::non_negative(self.token));
        let mut found = None;
        for i in 0.. {
            let next = if Some(i) == index {
                seq.next_element_seed(At(self.rest))?
            } else {
                seq.next_element::<IgnoredAny>()?.map(|_| None)
            };
            match next {
                Some(value) => found = found.or(value),
                None => break,
            }
        }
        Ok(found)
    }
}

/// Whether a member name is a reference token, its `~1` and `~0` unescaped.
struct Token<'a>(&'a str);

impl<'de> DeserializeSeed<'de> for Token<'_> {
    type Value = bool;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for Token<'_> {
    type Value = bool;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a member name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<bool, E> {
        Ok(unescape(self.0) == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value at a pointer is found through objects and arrays, its escapes undone. Integral floats are integers.
    #[test]
    fn a_pointer_finds_its_value_and_skips_the_rest() {
        let text = br#"{"order":{"lines":[{"sku":"MUG-1"},{"sku":"CUP-2","a/b~":3.0}]},"id":7}"#;
        let at = |at| pointer(text, at);
        assert_eq!(at("/id"), Some(Value::from(7)));
        assert_eq!(at("/order/lines/1/sku"), Some(Value::from("CUP-2")));
        assert_eq!(at("/order/lines/1/a~1b~0"), Some(Value::from(3)));
        assert_eq!(at(""), crate::value::json::from_slice(text).ok());
        for absent in ["/missing", "/id/x", "/order/lines/2", "/order/lines/01", "/order/lines/sku"] {
            assert_eq!(at(absent), None, "{absent}");
        }
    }
}
