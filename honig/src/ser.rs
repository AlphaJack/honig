//! Macros for the serializers of the runtime.

/// Serializer methods that each return `Err($refusal)`: shapes that the serializer does not write.
macro_rules! refuse {
    ($ok:ty, $error:ty, $refusal:expr; $($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method(self, $(_: $ty),*) -> Result<$ok, $error> {
            Err($refusal)
        }
    )*};
}

/// The compound methods of a serializer, such as `serialize_seq`, that each return `Err($refusal)`.
macro_rules! refuse_compound {
    ($refusal:expr; $($kind:ident)*) => { $(refuse_compound!(@ $kind $refusal);)* };
    (@ seq $r:expr) => {
        fn serialize_seq(self, _: Option<usize>) -> ::core::result::Result<Self::SerializeSeq, Self::Error> {
            Err($r)
        }
    };
    (@ tuple $r:expr) => {
        fn serialize_tuple(self, _: usize) -> ::core::result::Result<Self::SerializeTuple, Self::Error> {
            Err($r)
        }
    };
    (@ tuple_struct $r:expr) => {
        fn serialize_tuple_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> ::core::result::Result<Self::SerializeTupleStruct, Self::Error> {
            Err($r)
        }
    };
    (@ tuple_variant $r:expr) => {
        fn serialize_tuple_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> ::core::result::Result<Self::SerializeTupleVariant, Self::Error> {
            Err($r)
        }
    };
    (@ map $r:expr) => {
        fn serialize_map(self, _: Option<usize>) -> ::core::result::Result<Self::SerializeMap, Self::Error> {
            Err($r)
        }
    };
    (@ struct $r:expr) => {
        fn serialize_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> ::core::result::Result<Self::SerializeStruct, Self::Error> {
            Err($r)
        }
    };
    (@ struct_variant $r:expr) => {
        fn serialize_struct_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> ::core::result::Result<Self::SerializeStructVariant, Self::Error> {
            Err($r)
        }
    };
}

/// Serializer methods that pass their arguments on to the serializer `S` that `Self` wraps.
macro_rules! forward_serializer {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method(self, $($arg: $ty),*) -> Result<S::Ok, S::Error> {
            let Self(inner, ..) = self;
            inner.$method($($arg),*)
        }
    )*};
}

/// Deserializer methods that deserialize through `$inner`, made of `self` as `$this`, with the visitor `$v` as
/// `$visitor`.
macro_rules! deserialize_through {
    (|$this:ident, $v:ident| $inner:expr, $visitor:expr; $($method:ident),* $(,)?) => {$(
        fn $method<V: serde::de::Visitor<'de>>(self, $v: V) -> Result<V::Value, Self::Error> {
            let $this = self;
            $inner.$method($visitor)
        }
    )*};
}

/// Calls `$m!` with `$prefix` and then each `serialize_*` method of one scalar: `bool`, every integer, `char` and `str`.
macro_rules! scalar_serializers {
    ($m:ident!($($prefix:tt)*)) => {
        $m!(
            $($prefix)*
            serialize_bool(v: bool),
            serialize_i8(v: i8),
            serialize_i16(v: i16),
            serialize_i32(v: i32),
            serialize_i64(v: i64),
            serialize_i128(v: i128),
            serialize_u8(v: u8),
            serialize_u16(v: u16),
            serialize_u32(v: u32),
            serialize_u64(v: u64),
            serialize_u128(v: u128),
            serialize_char(v: char),
            serialize_str(v: &str),
        );
    };
}

/// Calls `$m!` with `$prefix` and then each `serialize_*` method of a value that holds no other value and is no scalar.
macro_rules! empty_serializers {
    ($m:ident!($($prefix:tt)*)) => {
        $m!(
            $($prefix)*
            serialize_bytes(v: &[u8]),
            serialize_none(),
            serialize_unit(),
            serialize_unit_struct(name: &'static str),
            serialize_unit_variant(name: &'static str, index: u32, variant: &'static str),
        );
    };
}

/// Calls `$m!` with each method of `serde::Deserializer` and the arguments that it accepts before the visitor.
macro_rules! every_deserializer {
    ($m:ident) => {
        $m!(
            deserialize_any(),
            deserialize_bool(),
            deserialize_i8(),
            deserialize_i16(),
            deserialize_i32(),
            deserialize_i64(),
            deserialize_i128(),
            deserialize_u8(),
            deserialize_u16(),
            deserialize_u32(),
            deserialize_u64(),
            deserialize_u128(),
            deserialize_f32(),
            deserialize_f64(),
            deserialize_char(),
            deserialize_str(),
            deserialize_string(),
            deserialize_bytes(),
            deserialize_byte_buf(),
            deserialize_option(),
            deserialize_unit(),
            deserialize_unit_struct(name: &'static str),
            deserialize_newtype_struct(name: &'static str),
            deserialize_seq(),
            deserialize_tuple(len: usize),
            deserialize_tuple_struct(name: &'static str, len: usize),
            deserialize_map(),
            deserialize_struct(name: &'static str, fields: &'static [&'static str]),
            deserialize_enum(name: &'static str, variants: &'static [&'static str]),
            deserialize_identifier(),
            deserialize_ignored_any(),
        );
    };
}

/// Visitor methods that pass their value unchanged to `$inner`, the visitor that `self` as `$this` wraps.
macro_rules! forward_visits {
    (|$this:ident| $inner:expr; $($method:ident($ty:ty)),* $(,)?) => {$(
        fn $method<E: serde::de::Error>(self, v: $ty) -> Result<Self::Value, E> {
            let $this = self;
            $inner.$method(v)
        }
    )*};
}
