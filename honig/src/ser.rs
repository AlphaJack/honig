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
