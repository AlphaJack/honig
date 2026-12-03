//! Macros for the serializers of the runtime.

/// Serializer methods that each return `Err($refusal)`: shapes that the serializer does not write.
macro_rules! refuse {
    ($ok:ty, $error:ty, $refusal:expr; $($method:ident($($arg:ty),*)),* $(,)?) => {$(
        fn $method(self, $(_: $arg),*) -> Result<$ok, $error> {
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
            let Self(inner) = self;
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
