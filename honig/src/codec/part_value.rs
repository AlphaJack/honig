//! The parts of a multipart body, or the fields of a form, as a deserializer. Each decodes by its media type: a JSON part
//! straight into the type of its field, an XML part through its document, and any other part as wire text.

use std::borrow::Cow;

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::params::Text;
use crate::value::convert::{Convert, ConvertError, newtype};
use crate::value::newtype::Newtype;

/// The value of one part, or of the parts of a body.
pub(super) enum PartValue<'p> {
    /// Wire text: decoded as [`Convert`] decodes it. Copied only when its field is decoded.
    Text(Cow<'p, str>),
    /// The mark of raw bytes, or a nested body: decoded as [`Convert`] decodes it.
    Value(Value),
    /// A part sent as JSON. With `whole` (a positional part) every value is JSON. Otherwise (a named part) only an
    /// object or a list is: any other value is its text. With `explain` `serde_json` decodes it, for an error message that
    /// quotes none of the text.
    Json { text: &'p [u8], whole: bool, explain: bool },
    /// A part sent as XML: an object parses its document, anything else gets the raw bytes that `mark` refers to.
    #[cfg(all(feature = "xml", feature = "base64"))]
    Xml { text: &'p [u8], mark: String },
    /// Named parts: each name once, a repeated one with the list of its values in the order they came.
    Named(Vec<(Cow<'p, str>, Self)>),
    /// Parts without a name.
    List(Vec<Self>),
}

#[cfg(feature = "base64")]
impl<'p> PartValue<'p> {
    /// Adds a part named `name`: a name already there gets one more value.
    pub(super) fn push(named: &mut Vec<(Cow<'p, str>, Self)>, name: Cow<'p, str>, value: Self) {
        match named.iter_mut().find(|(n, _)| *n == name) {
            Some((_, first)) => first.repeat(value),
            None => named.push((name, value)),
        }
    }
}

impl PartValue<'_> {
    /// Adds `value` to the values of a name.
    pub(super) fn repeat(&mut self, value: Self) {
        if let Self::List(values) = self {
            values.push(value);
        } else {
            let first = std::mem::replace(self, Self::Value(Value::Null));
            *self = Self::List(vec![first, value]);
        }
    }

    /// Returns the value with every JSON part decoded by `serde_json`: after a failure, to say why.
    pub(super) fn explained(self) -> Self {
        match self {
            Self::Json { text, whole, .. } => Self::Json { text, whole, explain: true },
            Self::Named(named) => {
                Self::Named(named.into_iter().map(|(name, value)| (name, value.explained())).collect())
            }
            Self::List(items) => Self::List(items.into_iter().map(Self::explained).collect()),
            #[cfg(all(feature = "xml", feature = "base64"))]
            other @ Self::Xml { .. } => other,
            other @ (Self::Text(_) | Self::Value(_)) => other,
        }
    }

    /// Returns the value as wire text for [`Convert`]: a JSON or XML part is its text or mark, as it was sent.
    pub(super) fn into_value(self) -> Value {
        match self {
            Self::Text(text) => Value::String(text.into_owned()),
            Self::Value(v) => v,
            Self::Json { text, .. } => Value::String(String::from_utf8_lossy(text).into_owned()),
            #[cfg(all(feature = "xml", feature = "base64"))]
            Self::Xml { mark, .. } => Value::String(mark),
            Self::Named(named) => {
                Value::Object(named.into_iter().map(|(name, value)| (name.into_owned(), value.into_value())).collect())
            }
            Self::List(items) => Value::from_iter(items.into_iter().map(Self::into_value)),
        }
    }
}

/// How a method of the deserializer reads a part.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wants {
    /// An object: `deserialize_map` and `deserialize_struct`.
    Object,
    /// A list: `deserialize_seq` and the tuples.
    List,
    /// Whatever the value is: `deserialize_any`.
    Any,
    /// A scalar, an option, a newtype or an enum.
    Other,
}

/// The deserializer that answers `wants` of `value`, then the call itself on it.
macro_rules! dispatch {
    ($value:expr, $wants:expr, |$d:ident| $call:expr) => {
        match ($value, $wants) {
            (PartValue::Json { text, whole, explain }, wants)
                if whole
                    || wants == Wants::Object
                    || (wants == Wants::List && text.trim_ascii_start().starts_with(b"[")) =>
            {
                if explain {
                    crate::value::json::reread(text, |d| {
                        let decoded = {
                            let $d = crate::value::integral::Ints(&mut *d, text);
                            $call
                        }?;
                        crate::value::json::end(d, text).map(|()| decoded)
                    })
                    .map_err(ConvertError::from)
                } else {
                    crate::text::utf8(text)
                        .and_then(|json| {
                            crate::value::json::read(json, true, |$d| {
                                let $d = crate::value::integral::Ints($d, text);
                                $call
                            })
                            .ok()
                        })
                        .ok_or_else(|| ConvertError(String::new()))
                }
            }
            #[cfg(all(feature = "xml", feature = "base64"))]
            (PartValue::Xml { text, .. }, Wants::Object) => {
                let $d = Convert(xml_object(text)?);
                $call
            }
            (PartValue::Named(named), Wants::Object | Wants::Any) => {
                let $d = Parts::Named(named.into_iter(), None);
                $call
            }
            (PartValue::List(items), Wants::List | Wants::Any) => {
                let $d = Parts::List(items.into_iter());
                $call
            }
            (item @ PartValue::Json { .. }, Wants::List) => {
                let $d = Parts::List(vec![item].into_iter());
                $call
            }
            (PartValue::Text(text), _) => {
                let $d = Text(text);
                $call
            }
            (other, _) => {
                let $d = Convert(other.into_value());
                $call
            }
        }
    };
}

/// Returns the document of an XML part as an object. An empty root (`<address/>`) is an object with no properties set.
#[cfg(all(feature = "xml", feature = "base64"))]
fn xml_object(text: &[u8]) -> Result<Value, ConvertError> {
    match crate::codec::xml::tree::xml_document_value(text) {
        Ok(parsed @ Value::Object(_)) => Ok(parsed),
        Ok(Value::String(text)) if text.trim().is_empty() => Ok(Value::Object(serde_json::Map::new())),
        Ok(_) => Err(ConvertError("expected an object, found an XML element without children".to_owned())),
        Err(e) => Err(ConvertError(format!("invalid XML part: {e}"))),
    }
}

/// Deserializer methods of [`PartValue`] that read what `$wants` says.
macro_rules! part_methods {
    ($wants:expr; $($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'p>>(self, $($arg: $ty,)* v: V) -> Result<V::Value, ConvertError> {
            dispatch!(self, $wants, |d| d.$method($($arg,)* v))
        }
    )*};
}

impl<'p> Deserializer<'p> for PartValue<'p> {
    type Error = ConvertError;

    part_methods!(Wants::Object;
        deserialize_map(),
        deserialize_struct(name: &'static str, fields: &'static [&'static str]),
    );
    part_methods!(Wants::List;
        deserialize_seq(),
        deserialize_tuple(len: usize),
        deserialize_tuple_struct(name: &'static str, len: usize),
    );
    part_methods!(Wants::Any; deserialize_any());
    part_methods!(Wants::Other;
        deserialize_bool(), deserialize_i8(), deserialize_i16(), deserialize_i32(), deserialize_i64(),
        deserialize_i128(), deserialize_u8(), deserialize_u16(), deserialize_u32(), deserialize_u64(),
        deserialize_u128(), deserialize_f32(), deserialize_f64(), deserialize_char(), deserialize_str(),
        deserialize_string(), deserialize_bytes(), deserialize_byte_buf(), deserialize_unit(),
        deserialize_unit_struct(name: &'static str),
        deserialize_enum(name: &'static str, variants: &'static [&'static str]), deserialize_identifier(),
        deserialize_ignored_any(),
    );

    /// A part that was sent is never `null`.
    fn deserialize_option<V: Visitor<'p>>(self, v: V) -> Result<V::Value, ConvertError> {
        if let Self::Value(value) = self {
            return Convert(value).deserialize_option(v);
        }
        v.visit_some(self)
    }

    /// A newtype reads its inner value from the part. `Binary`, a decimal and a `const` read the part as sent.
    fn deserialize_newtype_struct<V: Visitor<'p>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        if let Self::Value(value) = self {
            return Convert(value).deserialize_newtype_struct(name, v);
        }
        match Newtype::of(name) {
            Newtype::Binary | Newtype::RawValue | Newtype::Const => {
                Convert(self.into_value()).deserialize_newtype_struct(name, v)
            }
            Newtype::Buffered | Newtype::Other => newtype(self, name, v),
        }
    }
}

/// The named parts as a map, or the parts without a name as a list.
enum Parts<'p> {
    Named(std::vec::IntoIter<(Cow<'p, str>, PartValue<'p>)>, Option<PartValue<'p>>),
    List(std::vec::IntoIter<PartValue<'p>>),
}

impl<'de> Deserializer<'de> for Parts<'de> {
    type Error = ConvertError;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        match self {
            Self::Named(..) => v.visit_map(self),
            Self::List(..) => v.visit_seq(self),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

impl<'p> MapAccess<'p> for Parts<'p> {
    type Error = ConvertError;

    fn next_key_seed<K: DeserializeSeed<'p>>(&mut self, seed: K) -> Result<Option<K::Value>, ConvertError> {
        let Self::Named(entries, value) = self else { return Ok(None) };
        let Some((name, sent)) = entries.next() else { return Ok(None) };
        *value = Some(sent);
        seed.deserialize(Text(name)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'p>>(&mut self, seed: V) -> Result<V::Value, ConvertError> {
        let Self::Named(_, value) = self else { return Err(de::Error::custom("a value without a name")) };
        seed.deserialize(value.take().unwrap_or(PartValue::Value(Value::Null)))
    }
}

impl<'p> SeqAccess<'p> for Parts<'p> {
    type Error = ConvertError;

    fn next_element_seed<T: DeserializeSeed<'p>>(&mut self, seed: T) -> Result<Option<T::Value>, ConvertError> {
        let Self::List(items) = self else { return Ok(None) };
        items.next().map(|item| seed.deserialize(item)).transpose()
    }
}

#[cfg(all(test, feature = "xml", feature = "base64"))]
mod tests {
    use std::collections::BTreeMap;

    use serde::Deserialize;

    use super::PartValue;

    type Fields = BTreeMap<String, String>;

    /// A part declared XML is parsed as XML when an object is wanted. A part of another media type is not.
    #[test]
    fn an_xml_part_is_read_as_an_object() {
        let part = |text: &'static str, media: &str| {
            crate::value::binary::raw_parts(|| {
                let mark = crate::value::binary::raw_mark(&bytes::Bytes::from(text), None, Some(media));
                let value = if crate::media::is_xml_media(media) {
                    PartValue::Xml { text: text.as_bytes(), mark }
                } else {
                    PartValue::Value(serde_json::Value::String(mark))
                };
                Fields::deserialize(value).ok()
            })
        };
        assert_eq!(part("<a><b>1</b></a>", "application/xml"), Some(Fields::from([("b".into(), "1".into())])));
        assert_eq!(part("<a/>", "application/xml"), Some(Fields::new()));
        assert_eq!(part("<a>x</a>", "application/xml"), None);
        assert_eq!(part("<a><b>1</b></a>", "text/plain"), None, "not declared XML");
    }
}
