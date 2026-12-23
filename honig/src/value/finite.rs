//! Writing numbers as JSON has them. A JSON number (RFC 8259 section 6) is finite. So an `OpenAPI` `number` has no
//! `NaN` and no infinity. `serde_json` writes those as `null`, which a non-nullable field never is. Through
//! [`Finite`] they are an error instead. [`With`] also writes a raw value (a `Decimal`) under the struct name that a
//! JSON engine other than `serde_json` writes as it is.

use std::fmt::Display;

use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};

use crate::value::newtype::RAW_VALUE;

/// `T` encoded with every `f32` and `f64` in it checked to be finite.
pub(crate) struct Finite<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + ?Sized> Serialize for Finite<'_, T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(Checked(s, Rules { finite: true, raw: RAW_VALUE }))
    }
}

/// What [`Checked`] does at every depth.
#[derive(Clone, Copy)]
pub(crate) struct Rules {
    /// Refuse a float that is not finite.
    pub finite: bool,
    /// The struct name and field key that a raw value is written under.
    pub raw: &'static str,
}

impl Rules {
    fn raw(self, name: &'static str) -> &'static str {
        if name == RAW_VALUE { self.raw } else { name }
    }
}

/// `T` encoded with the rules `.1` at every depth.
pub(crate) struct With<'a, T: ?Sized>(pub &'a T, pub Rules);

impl<T: Serialize + ?Sized> Serialize for With<'_, T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(Checked(s, self.1))
    }
}

/// Returns the error for a float JSON cannot represent.
fn not_finite<E: ser::Error>(v: impl Display) -> E {
    E::custom(format!("{v} is not a JSON number: OpenAPI numbers are finite"))
}

/// A serializer that applies [`Rules`]. It passes everything else to `S` with its compound parts too.
struct Checked<S>(S, Rules);

impl<S: Serializer> Serializer for Checked<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = Checked<S::SerializeSeq>;
    type SerializeTuple = Checked<S::SerializeTuple>;
    type SerializeTupleStruct = Checked<S::SerializeTupleStruct>;
    type SerializeTupleVariant = Checked<S::SerializeTupleVariant>;
    type SerializeMap = Checked<S::SerializeMap>;
    type SerializeStruct = Checked<S::SerializeStruct>;
    type SerializeStructVariant = Checked<S::SerializeStructVariant>;

    scalar_serializers!(forward_serializer!());
    empty_serializers!(forward_serializer!());

    fn serialize_f32(self, v: f32) -> Result<S::Ok, S::Error> {
        if v.is_finite() || !self.1.finite { self.0.serialize_f32(v) } else { Err(not_finite(v)) }
    }

    fn serialize_f64(self, v: f64) -> Result<S::Ok, S::Error> {
        if v.is_finite() || !self.1.finite { self.0.serialize_f64(v) } else { Err(not_finite(v)) }
    }

    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_some(&With(v, self.1))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, name: &'static str, v: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_struct(name, &With(v, self.1))
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_variant(name, index, variant, &With(v, self.1))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, S::Error> {
        self.0.serialize_seq(len).map(|c| Checked(c, self.1))
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, S::Error> {
        self.0.serialize_tuple(len).map(|c| Checked(c, self.1))
    }

    fn serialize_tuple_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeTupleStruct, S::Error> {
        self.0.serialize_tuple_struct(name, len).map(|c| Checked(c, self.1))
    }

    fn serialize_tuple_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, S::Error> {
        self.0.serialize_tuple_variant(name, index, variant, len).map(|c| Checked(c, self.1))
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, S::Error> {
        self.0.serialize_map(len).map(|c| Checked(c, self.1))
    }

    fn serialize_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeStruct, S::Error> {
        self.0.serialize_struct(self.1.raw(name), len).map(|c| Checked(c, self.1))
    }

    fn serialize_struct_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, S::Error> {
        self.0.serialize_struct_variant(name, index, variant, len).map(|c| Checked(c, self.1))
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }
}

/// The compound parts. Each element, key, value and field is checked. Then `end` runs as `S` has it.
macro_rules! compound {
    ($trait:ident { $($method:ident($($arg:ident: $ty:ty),*);)* }) => {
        impl<S: $trait> $trait for Checked<S> {
            type Ok = S::Ok;
            type Error = S::Error;
            $(
                fn $method<T: Serialize + ?Sized>(&mut self, $($arg: $ty,)* v: &T) -> Result<(), S::Error> {
                    let Self(inner, rules) = self;
                    inner.$method($($arg,)* &With(v, *rules))
                }
            )*
            fn end(self) -> Result<S::Ok, S::Error> {
                self.0.end()
            }
        }
    };
}

compound!(SerializeSeq { serialize_element(); });
compound!(SerializeTuple { serialize_element(); });
compound!(SerializeTupleStruct { serialize_field(); });
compound!(SerializeTupleVariant { serialize_field(); });
compound!(SerializeStructVariant { serialize_field(key: &'static str); });

impl<S: SerializeStruct> SerializeStruct for Checked<S> {
    type Ok = S::Ok;
    type Error = S::Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), S::Error> {
        let Self(inner, rules) = self;
        inner.serialize_field(rules.raw(key), &With(v, *rules))
    }

    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeMap> SerializeMap for Checked<S> {
    type Ok = S::Ok;
    type Error = S::Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result<(), S::Error> {
        self.0.serialize_key(&With(k, self.1))
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), S::Error> {
        self.0.serialize_value(&With(v, self.1))
    }

    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Serialize)]
    struct Reading {
        at: Vec<Option<f64>>,
        by: std::collections::BTreeMap<String, f32>,
    }

    #[test]
    fn a_non_finite_float_anywhere_is_an_error_and_a_finite_one_is_written() {
        let ok = Reading { at: vec![Some(1.5), None], by: [("x".to_owned(), 2.0)].into() };
        assert_eq!(serde_json::to_string(&Finite(&ok)).unwrap(), r#"{"at":[1.5,null],"by":{"x":2.0}}"#);
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let nested = Reading { at: vec![Some(invalid)], by: std::collections::BTreeMap::new() };
            let e = serde_json::to_string(&Finite(&nested)).unwrap_err().to_string();
            assert!(e.contains("is not a JSON number"), "{e}");
        }
        let by = Reading { at: vec![], by: [("x".to_owned(), f32::NAN)].into() };
        assert!(serde_json::to_value(Finite(&by)).is_err(), "a map value too");
    }
}
