//! The members of an object in the order that its `Serialize` writes them: their names alone, or with their values.

use std::fmt;

use serde::Serialize;
use serde::ser::{self, Impossible, SerializeMap, SerializeStruct, Serializer};

/// Returns the names of the members of `v` in the order its `Serialize` writes them: a struct's field order. Empty for
/// a value that is no object. A `serde_json` map would sort them.
pub(crate) fn key_order<T: Serialize + ?Sized>(v: &T) -> Vec<String> {
    v.serialize(Keys { values: false }).unwrap_or_default().into_iter().map(|(k, _)| k).collect()
}

/// Returns the members of `v` with their values as JSON, in the order its `Serialize` writes them. `None` for a value
/// that is no object. One pass and no sorted map, as `serde_json` would make.
///
/// # Errors
/// A value that does not encode as JSON, such as a `NaN`.
pub(crate) fn members<T: Serialize + ?Sized>(
    v: &T,
) -> Result<Option<Vec<(String, serde_json::Value)>>, crate::ClientError> {
    match v.serialize(Keys { values: true }) {
        Ok(members) => Ok(Some(members)),
        Err(NoObject(None)) => Ok(None),
        Err(NoObject(Some(why))) => Err(crate::ClientError::Encode(why)),
    }
}

/// Not an object: no names to give. Or a value that does not encode, with why.
#[derive(Debug)]
struct NoObject(Option<String>);

impl fmt::Display for NoObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.as_deref().unwrap_or("not an object"))
    }
}

impl std::error::Error for NoObject {}

impl ser::Error for NoObject {
    fn custom<T: fmt::Display>(why: T) -> Self {
        Self(Some(why.to_string()))
    }
}

/// Collects the members of the object it encodes, with their values when `values`.
struct Keys {
    values: bool,
}

/// The members collected so far. A value is `Null` when only names are collected.
struct Names {
    values: bool,
    members: Vec<(String, serde_json::Value)>,
}

impl Names {
    fn value<T: Serialize + ?Sized>(&self, v: &T) -> Result<serde_json::Value, NoObject> {
        if self.values {
            crate::error::to_value(v).map_err(|e| NoObject(Some(e.to_string())))
        } else {
            Ok(serde_json::Value::Null)
        }
    }
}

impl SerializeStruct for Names {
    type Ok = Vec<(String, serde_json::Value)>;
    type Error = NoObject;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), NoObject> {
        let value = self.value(v)?;
        self.members.push((key.to_owned(), value));
        Ok(())
    }
    fn end(self) -> Result<Self::Ok, NoObject> {
        Ok(self.members)
    }
}

impl SerializeMap for Names {
    type Ok = Vec<(String, serde_json::Value)>;
    type Error = NoObject;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), NoObject> {
        // A name that is no text (a number) is written as JSON writes it.
        self.members.extend(crate::value::scalar::scalar_text(key).map(|k| (k, serde_json::Value::Null)));
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NoObject> {
        let value = self.value(v)?;
        if let Some((_, slot)) = self.members.last_mut() {
            *slot = value;
        }
        Ok(())
    }
    fn end(self) -> Result<Self::Ok, NoObject> {
        Ok(self.members)
    }
}

impl Serializer for Keys {
    type Ok = Vec<(String, serde_json::Value)>;
    type Error = NoObject;
    type SerializeSeq = Impossible<Vec<(String, serde_json::Value)>, NoObject>;
    type SerializeTuple = Impossible<Vec<(String, serde_json::Value)>, NoObject>;
    type SerializeTupleStruct = Impossible<Vec<(String, serde_json::Value)>, NoObject>;
    type SerializeTupleVariant = Impossible<Vec<(String, serde_json::Value)>, NoObject>;
    type SerializeMap = Names;
    type SerializeStruct = Names;
    type SerializeStructVariant = Impossible<Vec<(String, serde_json::Value)>, NoObject>;

    // Every kind of value but an object: no names.
    scalar_serializers!(refuse!(Vec<(String, serde_json::Value)>, NoObject, NoObject(None);));
    empty_serializers!(refuse!(Vec<(String, serde_json::Value)>, NoObject, NoObject(None);));
    refuse!(Vec<(String, serde_json::Value)>, NoObject, NoObject(None); serialize_f32(v: f32), serialize_f64(v: f64));

    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<Vec<(String, serde_json::Value)>, NoObject> {
        v.serialize(self)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        v: &T,
    ) -> Result<Vec<(String, serde_json::Value)>, NoObject> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Vec<(String, serde_json::Value)>, NoObject> {
        Err(NoObject(None))
    }
    refuse_compound!(NoObject(None); seq tuple tuple_struct tuple_variant struct_variant);
    fn serialize_map(self, len: Option<usize>) -> Result<Names, NoObject> {
        Ok(Names { values: self.values, members: Vec::with_capacity(len.unwrap_or_default()) })
    }
    fn serialize_struct(self, _: &'static str, len: usize) -> Result<Names, NoObject> {
        Ok(Names { values: self.values, members: Vec::with_capacity(len) })
    }
}

#[cfg(test)]
mod tests {
    #[derive(serde::Serialize)]
    struct Pair {
        b: u8,
        a: u8,
    }

    #[derive(serde::Serialize)]
    struct Wrapped(Pair);

    #[derive(serde::Serialize)]
    enum Tagged {
        Pair(Pair),
    }

    /// An object inside an `Option` or a newtype has the names of the object, in its order.
    #[test]
    fn a_wrapped_object_has_the_names_of_the_object() {
        assert_eq!(super::key_order(&Some(Pair { b: 1, a: 2 })), ["b", "a"]);
        assert_eq!(super::key_order(&Wrapped(Pair { b: 1, a: 2 })), ["b", "a"]);
    }

    /// A newtype variant is an object of one member, the variant: not the members of what it holds.
    #[test]
    fn a_newtype_variant_is_no_object_of_members() {
        assert!(matches!(super::members(&Tagged::Pair(Pair { b: 1, a: 2 })), Ok(None)));
    }
}
