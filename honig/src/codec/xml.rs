//! XML bodies shaped by the `xml` objects of the schemas: encoded from their types and decoded into them.

use std::borrow::Cow;

use serde::de::value::{StrDeserializer, StringDeserializer};
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

use serde::Serialize;

use crate::ClientError;
use crate::text::{DecodeError, DecodeSide};
use crate::value::convert::Convert;
use crate::value::convert::ConvertError;

mod stream;
pub(crate) mod tree;

use tree::encode::EncodeError;
use tree::{Role, Root, Xml, XmlNode, XmlShape, parse};

/// Decodes an XML body: a response with its status, or a request.
/// Errors: the body is not well-formed XML or does not match the type.
pub fn xml_decode<T: DeserializeOwned + XmlShape, S: DecodeSide>(side: S, body: &[u8]) -> Result<T, S::Error> {
    decode_as(body, T::xml()).map_err(|e| side.fail(e))
}

/// Decodes an XML body that is a list or a value, as [`xml_decode`] does.
///
/// The one field of `root`, `value`, is the items or the text of the root element.
/// Errors: the body is not well-formed XML or does not match the type.
pub fn xml_decode_root<T: DeserializeOwned, S: DecodeSide>(
    side: S,
    body: &[u8],
    root: &'static XmlNode,
) -> Result<T, S::Error> {
    decode_as::<Root<T>>(body, root).map(|r| r.value).map_err(|e| side.fail(e))
}

/// Encodes an XML body. `null` is written as `xsi:nil="true"`.
/// Errors: the value does not encode.
pub fn xml_encode<T: Serialize + XmlShape>(v: &T) -> Result<Vec<u8>, ClientError> {
    Ok(tree::encode::body(v, T::xml())?.into_bytes())
}

/// Encodes an XML body that is a list or a value, with the `root` of [`xml_decode_root`].
/// Errors: the value does not encode.
pub fn xml_encode_root<T: Serialize + ?Sized>(v: &T, root: &'static XmlNode) -> Result<Vec<u8>, ClientError> {
    Ok(tree::encode::body(&Root { value: v }, root)?.into_bytes())
}

impl From<EncodeError> for ClientError {
    fn from(e: EncodeError) -> Self {
        Self::Encode(e.to_string())
    }
}

/// Decodes an XML body whose root element has the shape `node`.
fn decode_as<T: DeserializeOwned>(body: &[u8], node: &'static XmlNode) -> Result<T, DecodeError> {
    let text = crate::text::utf8_body(body)?;
    if let Some(v) = stream::decode(text, node) {
        return Ok(v);
    }
    let value = parse(text, Role::Shaped(node)).map_err(|e| DecodeError::malformed(body, e))?;
    T::deserialize(XmlDe(value)).map_err(|e| DecodeError::invalid(body, e))
}

/// Decodes an [`Xml`] value into a type as [`Convert`] decodes a `Value`. Text goes through `Convert` itself. So a number
/// or a boolean in the text of an element decodes the same. Objects and lists are decoded without a `Value`.
struct XmlDe(Xml);

impl<'de> Deserializer<'de> for XmlDe {
    type Error = ConvertError;

    deserialize_through!(
        |this, v| Convert(this.0.into_value()), v;
        deserialize_bool,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_unit,
        deserialize_identifier
    );

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        match self.0 {
            Xml::List(items) => v.visit_seq(XmlSeq(items.into_iter())),
            Xml::Obj(props) => v.visit_map(XmlMap(props.into_iter(), None)),
            leaf @ (Xml::Null | Xml::Text(_)) => Convert(leaf.into_value()).deserialize_any(v),
        }
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        self.deserialize_seq(v)
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        self.deserialize_seq(v)
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        match self.0 {
            Xml::Null => v.visit_none(),
            other @ (Xml::Text(_) | Xml::List(_) | Xml::Obj(_)) => v.visit_some(Self(other)),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        Convert(self.0.into_value()).deserialize_unit_struct(name, v)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        match self.0 {
            leaf @ (Xml::Null | Xml::Text(_)) => Convert(leaf.into_value()).deserialize_newtype_struct(name, v),
            other @ (Xml::List(_) | Xml::Obj(_)) => crate::value::convert::newtype(Self(other), name, v),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        match self.0 {
            Xml::List(items) => v.visit_seq(XmlSeq(items.into_iter())),
            // A single repeated element arrives alone.
            obj @ Xml::Obj(_) => v.visit_seq(XmlSeq(vec![obj].into_iter())),
            leaf @ (Xml::Null | Xml::Text(_)) => Convert(leaf.into_value()).deserialize_seq(v),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _len: usize, v: V) -> Result<V::Value, ConvertError> {
        self.deserialize_seq(v)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _n: &'static str,
        _len: usize,
        v: V,
    ) -> Result<V::Value, ConvertError> {
        self.deserialize_seq(v)
    }

    fn deserialize_map<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        match self.0 {
            Xml::Obj(props) => v.visit_map(XmlMap(props.into_iter(), None)),
            other @ (Xml::Null | Xml::Text(_) | Xml::List(_)) => Convert(other.into_value()).deserialize_map(v),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _n: &'static str,
        _f: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, ConvertError> {
        self.deserialize_map(v)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, ConvertError> {
        Convert(self.0.into_value()).deserialize_enum(name, variants, v)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_unit()
    }
}

struct XmlSeq(std::vec::IntoIter<Xml>);

impl<'de> SeqAccess<'de> for XmlSeq {
    type Error = ConvertError;
    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, ConvertError> {
        self.0.next().map(|v| seed.deserialize(XmlDe(v))).transpose()
    }
}

struct XmlMap(std::vec::IntoIter<(Cow<'static, str>, Xml)>, Option<Xml>);

impl<'de> MapAccess<'de> for XmlMap {
    type Error = ConvertError;
    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, ConvertError> {
        match self.0.next() {
            Some((k, v)) => {
                self.1 = Some(v);
                // A name and never a value to convert. The property name of a schema is borrowed without a copy.
                match k {
                    Cow::Borrowed(k) => seed.deserialize(StrDeserializer::<ConvertError>::new(k)).map(Some),
                    Cow::Owned(k) => seed.deserialize(StringDeserializer::<ConvertError>::new(k)).map(Some),
                }
            }
            None => Ok(None),
        }
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, ConvertError> {
        seed.deserialize(XmlDe(self.1.take().unwrap_or(Xml::Null)))
    }
}
