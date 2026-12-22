//! The names that a type of Honig asks a deserializer or a serializer for, in place of the name of a newtype struct.

/// The struct name of `serde_json::value::RawValue`: the raw text of a value. `Decimal` writes itself as one.
pub(crate) const RAW_VALUE: &str = "$serde_json::private::RawValue";

/// The struct name that `sonic-rs` answers with the raw text of a value (`LazyValue`). Only its own deserializer and
/// serializer see it.
pub(crate) const SONIC_RAW_VALUE: &str = "$sonic_rs::LazyValue";

/// The name of a `const` type.
pub(crate) const CONST: &str = concat!(env!("CARGO_PKG_NAME"), "::Const");

/// The name of a checked type that buffers its value.
pub(crate) const BUFFERED: &str = concat!(env!("CARGO_PKG_NAME"), "::Buffered");

/// The name of [`Binary`](crate::Binary).
pub(crate) const BINARY: &str = concat!(env!("CARGO_PKG_NAME"), "::Binary");

/// What a type asks of a deserializer of wire text by the name of a newtype struct. Each such deserializer matches on
/// it, so it decides on every name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Newtype {
    /// [`BINARY`]: the marker of a part's bytes, as it is.
    Binary,
    /// [`BUFFERED`]: the value as `Some`, which JSON never answers.
    Buffered,
    /// [`CONST`]: the text as sent, not the number or the boolean that it spells.
    Const,
    /// [`RAW_VALUE`]: the text as sent, with every digit of a number.
    RawValue,
    /// Any other name: a newtype struct, which is its inner value.
    Other,
}

impl Newtype {
    /// Returns what the newtype struct `name` asks for.
    pub(crate) fn of(name: &str) -> Self {
        match name {
            BINARY => Self::Binary,
            BUFFERED => Self::Buffered,
            CONST => Self::Const,
            RAW_VALUE => Self::RawValue,
            _ => Self::Other,
        }
    }
}
