//! Macros for the serializers of the runtime.

/// Serializer methods that each return `Err($refusal)`: shapes that the serializer does not write.
macro_rules! refuse {
    ($ok:ty, $error:ty, $refusal:expr; $($method:ident($($arg:ty),*)),* $(,)?) => {$(
        fn $method(self, $(_: $arg),*) -> Result<$ok, $error> {
            Err($refusal)
        }
    )*};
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
