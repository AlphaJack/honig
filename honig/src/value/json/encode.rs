//! Writes a value as compact JSON. The engine writes each scalar. The names of struct fields are copied: the compiler
//! knows them, so it finds out while it builds which ones need no escape.

use serde::Serialize;
use serde::ser::{
    Error as _, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};

use super::imp::{EngineError, write_scalar};
use crate::value::finite::not_finite;
use crate::value::newtype::RAW_VALUE;

/// The struct name of a `serde_json::Number` with the feature `arbitrary_precision` of `serde_json`.
const ARBITRARY_NUMBER: &str = "$serde_json::private::Number";

/// The bytes reserved for JSON text before it is written, as `serde_json::to_string` reserves.
const ENCODED_CAPACITY: usize = 128;

/// Appends `v` as JSON text to `out`. With `finite`, a float JSON cannot write is an error.
pub(crate) fn to_writer<T: Serialize + ?Sized>(out: &mut Vec<u8>, v: &T, finite: bool) -> Result<(), String> {
    out.reserve(ENCODED_CAPACITY);
    v.serialize(Encoder { out, finite, raw: false }).map_err(|e| e.to_string())
}

/// Writes one JSON value to `out`.
struct Encoder<'a> {
    out: &'a mut Vec<u8>,
    /// Refuse a float that is not finite.
    finite: bool,
    /// Copy a string as it is: it is JSON text.
    raw: bool,
}

impl<'a> Encoder<'a> {
    #[inline]
    fn compound(self, open: u8, close: u8) -> Compound<'a> {
        self.out.push(open);
        Compound { encoder: self, first: true, variant: false, close }
    }

    /// Opens the object of an enum variant: its name is the only key.
    fn variant(&mut self, name: &'static str) -> Result<(), EngineError> {
        self.out.push(b'{');
        write_scalar(self.out, name)?;
        self.out.push(b':');
        Ok(())
    }
}

macro_rules! integers {
    ($($method:ident($ty:ty)),* $(,)?) => {$(
        #[inline]
        fn $method(self, v: $ty) -> Result<(), EngineError> {
            self.out.extend_from_slice(itoa::Buffer::new().format(v).as_bytes());
            Ok(())
        }
    )*};
}

macro_rules! floats {
    ($($method:ident($ty:ty)),*) => {$(
        fn $method(self, v: $ty) -> Result<(), EngineError> {
            if self.finite && !v.is_finite() { Err(not_finite(v)) } else { write_scalar(self.out, &v) }
        }
    )*};
}

impl<'a> Serializer for Encoder<'a> {
    type Ok = ();
    type Error = EngineError;
    type SerializeSeq = Compound<'a>;
    type SerializeTuple = Compound<'a>;
    type SerializeTupleStruct = Compound<'a>;
    type SerializeTupleVariant = Compound<'a>;
    type SerializeMap = Compound<'a>;
    type SerializeStruct = Compound<'a>;
    type SerializeStructVariant = Compound<'a>;

    integers!(
        serialize_i8(i8),
        serialize_i16(i16),
        serialize_i32(i32),
        serialize_i64(i64),
        serialize_i128(i128),
        serialize_u8(u8),
        serialize_u16(u16),
        serialize_u32(u32),
        serialize_u64(u64),
        serialize_u128(u128),
    );

    #[inline]
    fn serialize_bool(self, v: bool) -> Result<(), EngineError> {
        self.out.extend_from_slice(if v { b"true" } else { b"false" });
        Ok(())
    }

    floats!(serialize_f32(f32), serialize_f64(f64));

    fn serialize_char(self, v: char) -> Result<(), EngineError> {
        write_scalar(self.out, &v)
    }

    #[inline]
    fn serialize_str(self, v: &str) -> Result<(), EngineError> {
        if self.raw {
            self.out.extend_from_slice(v.as_bytes());
            return Ok(());
        }
        write_scalar(self.out, v)
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<(), EngineError> {
        self.collect_seq(v)
    }

    fn serialize_none(self) -> Result<(), EngineError> {
        self.serialize_unit()
    }

    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<(), EngineError> {
        v.serialize(self)
    }

    #[inline]
    fn serialize_unit(self) -> Result<(), EngineError> {
        self.out.extend_from_slice(b"null");
        Ok(())
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<(), EngineError> {
        self.serialize_unit()
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), EngineError> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<(), EngineError> {
        v.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<(), EngineError> {
        self.variant(variant)?;
        v.serialize(Encoder { out: &mut *self.out, ..self })?;
        self.out.push(b'}');
        Ok(())
    }

    #[inline]
    fn serialize_seq(self, _: Option<usize>) -> Result<Compound<'a>, EngineError> {
        Ok(self.compound(b'[', b']'))
    }

    fn serialize_tuple(self, _: usize) -> Result<Compound<'a>, EngineError> {
        Ok(self.compound(b'[', b']'))
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Compound<'a>, EngineError> {
        Ok(self.compound(b'[', b']'))
    }

    fn serialize_tuple_variant(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Compound<'a>, EngineError> {
        self.variant(variant)?;
        Ok(Compound { variant: true, ..self.compound(b'[', b']') })
    }

    #[inline]
    fn serialize_map(self, _: Option<usize>) -> Result<Compound<'a>, EngineError> {
        Ok(self.compound(b'{', b'}'))
    }

    #[inline]
    fn serialize_struct(self, name: &'static str, _: usize) -> Result<Compound<'a>, EngineError> {
        if name == RAW_VALUE || name == ARBITRARY_NUMBER {
            let encoder = Self { raw: true, ..self };
            return Ok(Compound { encoder, first: true, variant: false, close: b'}' });
        }
        Ok(self.compound(b'{', b'}'))
    }

    fn serialize_struct_variant(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Compound<'a>, EngineError> {
        self.variant(variant)?;
        Ok(Compound { variant: true, ..self.compound(b'{', b'}') })
    }
}

/// An open list or object.
struct Compound<'a> {
    /// Writes the members. With `raw`, this is the struct of a raw value: its one field is JSON text.
    encoder: Encoder<'a>,
    first: bool,
    /// The value of an enum variant: the object around it closes too.
    variant: bool,
    close: u8,
}

impl Compound<'_> {
    #[inline]
    fn comma(&mut self) {
        if !std::mem::take(&mut self.first) {
            self.encoder.out.push(b',');
        }
    }

    #[inline]
    fn value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), EngineError> {
        v.serialize(Encoder { out: &mut *self.encoder.out, ..self.encoder })
    }

    #[inline]
    fn element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), EngineError> {
        self.comma();
        self.value(v)
    }

    #[expect(clippy::inline_always, reason = "`name` is a constant only where the call is inlined")]
    #[inline(always)]
    fn field<T: Serialize + ?Sized>(&mut self, name: &'static str, v: &T) -> Result<(), EngineError> {
        if self.encoder.raw {
            return self.value(v);
        }
        self.comma();
        if is_plain(name.as_bytes()) {
            self.encoder.out.push(b'"');
            self.encoder.out.extend_from_slice(name.as_bytes());
            self.encoder.out.extend_from_slice(b"\":");
        } else {
            write_scalar(self.encoder.out, name)?;
            self.encoder.out.push(b':');
        }
        self.value(v)
    }

    #[inline]
    fn key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), EngineError> {
        self.comma();
        let start = self.encoder.out.len();
        self.value(key)?;
        match self.encoder.out.get(start) {
            Some(b'"') => {}
            // A number or a boolean is a key as the string of its text.
            Some(b'-' | b'0'..=b'9' | b't' | b'f') => {
                self.encoder.out.insert(start, b'"');
                self.encoder.out.push(b'"');
            }
            _ => return Err(EngineError::custom("a key of a JSON object must be a string")),
        }
        self.encoder.out.push(b':');
        Ok(())
    }
}

/// Is `key` written without an escape (RFC 8259 section 7)?
#[expect(clippy::inline_always, reason = "it runs while the crate is built, for a constant `key`")]
#[inline(always)]
const fn is_plain(key: &[u8]) -> bool {
    let mut i = 0;
    while i < key.len() {
        if key[i] < b' ' || key[i] == b'"' || key[i] == b'\\' {
            return false;
        }
        i += 1;
    }
    true
}

macro_rules! compound {
    ($($trait:ident { $($method:ident($($name:ident)?) => $write:ident),* })*) => {$(
        impl $trait for Compound<'_> {
            type Ok = ();
            type Error = EngineError;

            $(
                #[inline(always)]
                fn $method<T: Serialize + ?Sized>(
                    &mut self,
                    $($name: &'static str,)?
                    v: &T,
                ) -> Result<(), EngineError> {
                    self.$write($($name,)? v)
                }
            )*

            #[inline]
            fn end(self) -> Result<(), EngineError> {
                if !self.encoder.raw {
                    self.encoder.out.push(self.close);
                }
                if self.variant {
                    self.encoder.out.push(b'}');
                }
                Ok(())
            }
        }
    )*};
}

compound!(
    SerializeSeq { serialize_element() => element }
    SerializeTuple { serialize_element() => element }
    SerializeTupleStruct { serialize_field() => element }
    SerializeTupleVariant { serialize_field() => element }
    SerializeMap { serialize_key() => key, serialize_value() => value }
    SerializeStruct { serialize_field(name) => field }
    SerializeStructVariant { serialize_field(name) => field }
);

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::value::RawValue;

    use super::*;

    #[derive(Serialize)]
    enum Payment {
        Cash,
        Card(&'static str),
        Split(u8, f64),
        Transfer { iban: &'static str, days: Option<i8> },
    }

    #[derive(Serialize)]
    struct Unit;

    #[derive(Serialize)]
    struct Pair(char, bool);

    #[derive(Serialize)]
    struct Order {
        id: i64,
        #[serde(rename = "a \"quoted\" \\ key\n")]
        escaped: &'static str,
        #[serde(rename = "größe")]
        size: f32,
        payments: Vec<Payment>,
        by_number: BTreeMap<i32, Option<Unit>>,
        units: (Unit, ()),
        by_flag: BTreeMap<bool, Pair>,
        by_name: BTreeMap<&'static str, i16>,
        total: Box<RawValue>,
        empty: [u8; 0],
        #[serde(flatten)]
        extra: BTreeMap<&'static str, u128>,
    }

    /// The struct that `serde_json::Number` writes itself as with `arbitrary_precision`.
    #[derive(Serialize)]
    #[serde(rename = "$serde_json::private::Number")]
    struct Number {
        #[serde(rename = "$serde_json::private::Number")]
        text: &'static str,
    }

    fn encoded<T: Serialize>(v: &T) -> Result<String, String> {
        crate::value::json::to_vec(v, true).map(|text| String::from_utf8(text).unwrap())
    }

    #[test]
    fn every_shape_is_written_as_serde_json_writes_it() {
        let order = Order {
            id: -7,
            escaped: "tab\t \u{1} \"é\"",
            size: 1.5,
            payments: vec![
                Payment::Cash,
                Payment::Card("4242"),
                Payment::Split(2, 0.1),
                Payment::Transfer { iban: "DE00", days: None },
            ],
            by_number: [(-1, Some(Unit)), (2, None)].into(),
            units: (Unit, ()),
            by_flag: [(true, Pair('"', false))].into(),
            by_name: [("", 1), ("a\"b", -2)].into(),
            total: RawValue::from_string("12.50".to_owned()).unwrap(),
            empty: [],
            extra: [("points", u128::MAX)].into(),
        };
        assert_eq!(encoded(&order).unwrap(), serde_json::to_string(&order).unwrap());
    }

    #[test]
    fn a_number_of_any_precision_is_written_as_its_digits() {
        assert_eq!(encoded(&[Number { text: "0.10000000000000000001" }]).unwrap(), "[0.10000000000000000001]");
    }

    #[test]
    fn a_list_is_no_key_of_an_object() {
        assert!(encoded(&BTreeMap::from([(vec![1], 2)])).is_err());
    }
}
