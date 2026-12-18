//! A union whose branches differ by JSON kind (each method is named after JSON Schema's `type` keyword), decoded straight from the deserializer: the value goes to the branch of
//! its kind in one pass, without a buffer.

use std::marker::PhantomData;

use serde::Deserializer;
use serde::de::value::{
    BoolDeserializer, BorrowedStrDeserializer, F64Deserializer, I64Deserializer, MapAccessDeserializer,
    SeqAccessDeserializer, StrDeserializer, StringDeserializer, U64Deserializer, UnitDeserializer,
};
use serde::de::{self, MapAccess, SeqAccess, Visitor};

use crate::violation::{Keyword, fail};

/// A union with at most one branch per JSON kind. Each method decodes the branch of its kind from `d`. A kind that no
/// branch takes keeps the default: it breaks [`ByKind::KEYWORD`].
pub trait ByKind<'de>: Sized {
    /// The keyword that a value of a kind no branch takes breaks: `oneOf` or `anyOf`.
    const KEYWORD: Keyword;

    /// Decodes `null`.
    /// Errors: no branch takes `null`, or its branch refuses it.
    fn null<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }

    /// Decodes a boolean.
    /// Errors: no branch takes a boolean, or its branch refuses it.
    fn boolean<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }

    /// Decodes an integer.
    /// Errors: no branch takes an integer, or its branch refuses it.
    fn integer<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }

    /// Decodes a number that is not an integer.
    /// Errors: no branch takes a number, or its branch refuses it.
    fn number<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }

    /// Decodes a string.
    /// Errors: no branch takes a string, or its branch refuses it.
    fn string<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }

    /// Decodes an array.
    /// Errors: no branch takes an array, or its branch refuses it.
    fn array<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }

    /// Decodes an object.
    /// Errors: no branch takes an object, or its branch refuses it.
    fn object<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(fail(Self::KEYWORD, "matches no variant"))
    }
}

/// Decodes `T` from `d` in one pass: the branch of the value's kind decodes it.
///
/// # Errors
/// No branch takes the value's kind, or that branch refuses the value.
pub fn by_kind<'de, T: ByKind<'de>, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    d.deserialize_any(KindVisitor(PhantomData))
}

/// Hands the value to the method of its kind.
struct KindVisitor<T>(PhantomData<T>);

impl<'de, T: ByKind<'de>> Visitor<'de> for KindVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<T, E> {
        T::boolean(BoolDeserializer::new(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<T, E> {
        T::integer(I64Deserializer::new(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<T, E> {
        T::integer(U64Deserializer::new(v))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<T, E> {
        T::number(F64Deserializer::new(v))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<T, E> {
        T::string(StrDeserializer::new(v))
    }

    fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<T, E> {
        T::string(BorrowedStrDeserializer::new(v))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<T, E> {
        T::string(StringDeserializer::new(v))
    }

    fn visit_unit<E: de::Error>(self) -> Result<T, E> {
        T::null(UnitDeserializer::new())
    }

    fn visit_none<E: de::Error>(self) -> Result<T, E> {
        self.visit_unit()
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
        d.deserialize_any(self)
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
        d.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<T, A::Error> {
        T::array(SeqAccessDeserializer::new(seq))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::object(MapAccessDeserializer::new(map))
    }
}
