//! Writing an object with one member set while it is encoded: no `serde_json::Value` of it is built first.

use serde::ser::{self, Impossible, Serialize, SerializeMap, SerializeStruct, Serializer};

use crate::value::newtype::RAW_VALUE;

/// `value` with the member `name` set to `member`: written in place of the member of that name, or after the others
/// when `value` writes none. A value that is no object is written as it is.
pub(crate) struct WithMember<'a, T: ?Sized, M: ?Sized> {
    pub value: &'a T,
    pub name: &'a str,
    pub member: &'a M,
}

impl<T: Serialize + ?Sized, M: Serialize + ?Sized> Serialize for WithMember<'_, T, M> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(Setter { inner: s, name: self.name, member: self.member })
    }
}

/// The serializer of [`WithMember`]: a struct or a map gets the member, a newtype or an option passes it inward, and
/// everything else goes to `inner` as it is.
struct Setter<'a, S, M: ?Sized> {
    inner: S,
    name: &'a str,
    member: &'a M,
}

/// The fields or entries of the object that gets the member.
pub(crate) struct Members<'a, S: Serializer, M: ?Sized> {
    map: S::SerializeMap,
    name: &'a str,
    member: &'a M,
    /// The member is written.
    set: bool,
    /// The last key written is `name`: its value is the member.
    at_name: bool,
}

impl<S: Serializer, M: Serialize + ?Sized> Members<'_, S, M> {
    fn field<T: Serialize + ?Sized>(&mut self, key: &str, v: &T) -> Result<(), S::Error> {
        if key == self.name {
            self.set = true;
            self.map.serialize_entry(key, self.member)
        } else {
            self.map.serialize_entry(key, v)
        }
    }

    fn finish(mut self) -> Result<S::Ok, S::Error> {
        if !self.set {
            self.map.serialize_entry(self.name, self.member)?;
        }
        self.map.end()
    }
}

/// A struct is written as a map: its fields and the member are both entries. A raw value stays a struct.
pub(crate) enum Fields<'a, S: Serializer, M: ?Sized> {
    Raw(S::SerializeStruct),
    Object(Members<'a, S, M>),
}

impl<'a, S: Serializer, M: Serialize + ?Sized> Setter<'a, S, M> {
    fn members(self) -> Result<Members<'a, S, M>, S::Error> {
        // No length: the member may be one more entry than `value` says it writes.
        let map = self.inner.serialize_map(None)?;
        Ok(Members { map, name: self.name, member: self.member, set: false, at_name: false })
    }
}

/// Serializer methods of [`Setter`] that pass their arguments on to `inner`.
macro_rules! forward_setter {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method(self, $($arg: $ty),*) -> Result<S::Ok, S::Error> {
            self.inner.$method($($arg),*)
        }
    )*};
}
impl<'a, S: Serializer, M: Serialize + ?Sized> Serializer for Setter<'a, S, M> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = S::SerializeSeq;
    type SerializeTuple = S::SerializeTuple;
    type SerializeTupleStruct = S::SerializeTupleStruct;
    type SerializeTupleVariant = S::SerializeTupleVariant;
    type SerializeMap = Members<'a, S, M>;
    type SerializeStruct = Fields<'a, S, M>;
    type SerializeStructVariant = S::SerializeStructVariant;

    scalar_serializers!(forward_setter!());
    empty_serializers!(forward_setter!());
    forward_setter!(serialize_f32(v: f32), serialize_f64(v: f64));

    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<S::Ok, S::Error> {
        v.serialize(self)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<S::Ok, S::Error> {
        v.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<S::Ok, S::Error> {
        self.inner.serialize_newtype_variant(name, index, variant, v)
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<S::SerializeSeq, S::Error> {
        self.inner.serialize_seq(len)
    }

    fn serialize_tuple(self, len: usize) -> Result<S::SerializeTuple, S::Error> {
        self.inner.serialize_tuple(len)
    }

    fn serialize_tuple_struct(self, name: &'static str, len: usize) -> Result<S::SerializeTupleStruct, S::Error> {
        self.inner.serialize_tuple_struct(name, len)
    }

    fn serialize_tuple_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<S::SerializeTupleVariant, S::Error> {
        self.inner.serialize_tuple_variant(name, index, variant, len)
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, S::Error> {
        self.members()
    }

    fn serialize_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeStruct, S::Error> {
        if name == RAW_VALUE {
            return self.inner.serialize_struct(name, len).map(Fields::Raw);
        }
        self.members().map(Fields::Object)
    }

    fn serialize_struct_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<S::SerializeStructVariant, S::Error> {
        self.inner.serialize_struct_variant(name, index, variant, len)
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }
}

impl<S: Serializer, M: Serialize + ?Sized> SerializeStruct for Fields<'_, S, M> {
    type Ok = S::Ok;
    type Error = S::Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), S::Error> {
        match self {
            Self::Raw(raw) => raw.serialize_field(key, v),
            Self::Object(members) => members.field(key, v),
        }
    }

    fn end(self) -> Result<S::Ok, S::Error> {
        match self {
            Self::Raw(raw) => raw.end(),
            Self::Object(members) => members.finish(),
        }
    }
}

impl<S: Serializer, M: Serialize + ?Sized> SerializeMap for Members<'_, S, M> {
    type Ok = S::Ok;
    type Error = S::Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result<(), S::Error> {
        self.at_name = k.serialize(IsName(self.name)).unwrap_or(false);
        self.set |= self.at_name;
        self.map.serialize_key(k)
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), S::Error> {
        if std::mem::take(&mut self.at_name) {
            self.map.serialize_value(self.member)
        } else {
            self.map.serialize_value(v)
        }
    }

    fn end(self) -> Result<S::Ok, S::Error> {
        self.finish()
    }
}

/// Whether a key is the string `.0`. A key that is no string is not.
struct IsName<'a>(&'a str);

/// A key that is no string.
#[derive(Debug)]
struct NotText;

impl std::fmt::Display for NotText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a key that is no string")
    }
}

impl std::error::Error for NotText {}

impl ser::Error for NotText {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self
    }
}

impl Serializer for IsName<'_> {
    type Ok = bool;
    type Error = NotText;
    type SerializeSeq = Impossible<bool, NotText>;
    type SerializeTuple = Impossible<bool, NotText>;
    type SerializeTupleStruct = Impossible<bool, NotText>;
    type SerializeTupleVariant = Impossible<bool, NotText>;
    type SerializeMap = Impossible<bool, NotText>;
    type SerializeStruct = Impossible<bool, NotText>;
    type SerializeStructVariant = Impossible<bool, NotText>;

    fn serialize_str(self, v: &str) -> Result<bool, NotText> {
        Ok(v == self.0)
    }

    fn serialize_char(self, v: char) -> Result<bool, NotText> {
        Ok(self.0.chars().eq([v]))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<bool, NotText> {
        v.serialize(self)
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<bool, NotText> {
        Ok(variant == self.0)
    }

    refuse!(bool, NotText, NotText;
        serialize_bool(v: bool), serialize_i8(v: i8), serialize_i16(v: i16), serialize_i32(v: i32),
        serialize_i64(v: i64), serialize_u8(v: u8), serialize_u16(v: u16), serialize_u32(v: u32),
        serialize_u64(v: u64), serialize_f32(v: f32), serialize_f64(v: f64), serialize_bytes(v: &[u8]),
        serialize_none(), serialize_unit(), serialize_unit_struct(name: &'static str),
    );
    refuse_compound!(NotText; seq tuple tuple_struct tuple_variant map struct struct_variant);

    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<bool, NotText> {
        Err(NotText)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<bool, NotText> {
        Err(NotText)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;

    use super::WithMember;

    #[derive(Serialize)]
    struct Restock {
        sku: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        #[serde(flatten)]
        extra: BTreeMap<String, u32>,
    }

    fn text(value: &impl Serialize, name: &str) -> String {
        serde_json::to_string(&WithMember { value, name, member: &7 }).unwrap()
    }

    /// The member replaces a field or an entry of that name where it stands, and comes last when there is none.
    #[test]
    fn the_member_replaces_its_name_or_comes_last() {
        let restock = |id| Restock { sku: "MUG-1", id, extra: BTreeMap::from([("lot".to_owned(), 2)]) };
        assert_eq!(text(&restock(Some(1)), "id"), r#"{"sku":"MUG-1","id":7,"lot":2}"#);
        assert_eq!(text(&restock(None), "id"), r#"{"sku":"MUG-1","lot":2,"id":7}"#);
        assert_eq!(text(&restock(None), "lot"), r#"{"sku":"MUG-1","lot":7}"#);
        assert_eq!(text(&Some(BTreeMap::from([("id", 1)])), "id"), r#"{"id":7}"#);
        assert_eq!(text(&[1, 2], "id"), "[1,2]");
    }
}
