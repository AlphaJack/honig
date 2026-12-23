//! Decoding a JSON object while the value of one of its members is kept as written: one pass over the text.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, Visitor};

use crate::json_pointer::unescape_token;
use crate::value::integral::Ints;
use crate::value::tagged::{Content, ContentVisitor, Key, KeyRef, plain};

/// Returns the member name that the pointer `at` refers to when it refers to a member of the top object.
pub(super) fn member(at: &str) -> Option<&str> {
    at.strip_prefix('/').filter(|name| !name.contains('/'))
}

/// Returns `text` decoded and the value of the member at the first pointer of `at` that it has, as written. Every
/// pointer of `at` refers to a member of the top object ([`member`]). Integral floats are integers. `None`: `text`
/// does not decode, or `T` does not decode it as an object.
pub(super) fn decode<'de, T: Deserialize<'de>>(text: &'de [u8], at: &[&str]) -> Option<(T, Option<Content<'de>>)> {
    let mut captured = Captured { object: false, member: None };
    let decoded = crate::value::json::read(crate::text::utf8(text)?, true, |d| {
        T::deserialize(Object { d: Ints(d, text), at, captured: &mut captured })
    });
    let decoded = decoded.ok()?;
    captured.object.then(|| (decoded, captured.member.map(|(_, value)| value)))
}

/// What a decode saw of the top value.
struct Captured<'de> {
    /// The top value was decoded as an object.
    object: bool,
    /// The index in `at` of the member found and its value. A member of a lower index replaces it.
    member: Option<(usize, Content<'de>)>,
}

/// The deserializer of the top value: an object is decoded through [`Members`].
struct Object<'a, 'de, D> {
    d: D,
    at: &'a [&'a str],
    captured: &'a mut Captured<'de>,
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Object<'_, 'de, D> {
    type Error = D::Error;

    deserialize_through!(
        |this, v| this.d, Visit { v, at: this.at, captured: this.captured };
        deserialize_any,
        deserialize_map,
    );

    deserialize_through!(
        |this, v| this.d, v;
        deserialize_bool,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_option,
        deserialize_unit,
        deserialize_seq,
        deserialize_identifier,
        deserialize_ignored_any,
    );

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, D::Error> {
        self.d.deserialize_struct(name, fields, Visit { v, at: self.at, captured: self.captured })
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, D::Error> {
        self.d.deserialize_unit_struct(name, v)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, D::Error> {
        self.d.deserialize_newtype_struct(name, v)
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, v: V) -> Result<V::Value, D::Error> {
        self.d.deserialize_tuple(len, v)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        len: usize,
        v: V,
    ) -> Result<V::Value, D::Error> {
        self.d.deserialize_tuple_struct(name, len, v)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, D::Error> {
        self.d.deserialize_enum(name, variants, v)
    }

    fn is_human_readable(&self) -> bool {
        self.d.is_human_readable()
    }
}

/// The visitor of the top value. Any value but an object fails, and `decode_correlated` decodes it again.
struct Visit<'a, 'de, V> {
    v: V,
    at: &'a [&'a str],
    captured: &'a mut Captured<'de>,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Visit<'_, 'de, V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.v.expecting(f)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<V::Value, A::Error> {
        self.captured.object = true;
        self.v.visit_map(Members { map, at: self.at, captured: self.captured, found: None })
    }
}

/// The members of the top object. The value of a member that `at` refers to is kept as written and decoded from that.
struct Members<'a, 'de, A> {
    map: A,
    at: &'a [&'a str],
    captured: &'a mut Captured<'de>,
    /// The index in `at` of the last key.
    found: Option<usize>,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Members<'_, 'de, A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, A::Error> {
        let Some(Key(name)) = self.map.next_key()? else { return Ok(None) };
        self.found = self.at.iter().position(|at| member(at).is_some_and(|token| unescape_token(token) == name));
        seed.deserialize(KeyRef(&name, PhantomData)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        match self.found.take() {
            Some(found) if self.captured.member.as_ref().is_none_or(|(first, _)| found < *first) => {
                let value = buffered(self.map.next_value_seed(ContentVisitor::Exact)?);
                let decoded = seed.deserialize(&value).map_err(de::Error::custom)?;
                self.captured.member = Some((found, value));
                Ok(decoded)
            }
            Some(_) | None => self.map.next_value_seed(seed),
        }
    }

    fn size_hint(&self) -> Option<usize> {
        self.map.size_hint()
    }
}

/// Returns raw text of a string without an escape, or of an integer in the range of `u64`, buffered: neither the value
/// nor the ID decoded from it needs the engine again.
fn buffered(value: Content<'_>) -> Content<'_> {
    let Content::Raw(text) = value else { return value };
    if let Some(s) = plain(text) {
        return Content::Str(Cow::Borrowed(s));
    }
    text.parse().map_or(value, Content::U64)
}
