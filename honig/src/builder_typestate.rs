//! The states of a generated builder: one type parameter per required value, `Unset` until its setter runs, so
//! `build` exists once each is set. The builder stores the values; these types only mark the state. A setter of a
//! builder whose values parse accepts `impl TryInto` and keeps the first value that does not parse; `build` returns it,
//! or the value. A builder whose values cannot fail accepts `impl Into` and `build` returns the value.

use std::fmt;
use std::marker::PhantomData;

use crate::BuildError;

/// The state of a required value that a builder has not got yet.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unset;

/// The state of a required value of type `T` that a builder got and tried to parse.
#[derive(Debug, Clone, Copy)]
pub struct Checked<T>(PhantomData<T>);

/// The state of a required value of type `T` that a builder got.
#[derive(Debug, Clone, Copy)]
pub struct Set<T>(PhantomData<T>);

/// Returns the value of a required member whose state is `Set`: the type of the builder proves that its setter
/// stored it.
#[doc(hidden)]
#[expect(
    clippy::expect_used,
    reason = "a builder reaches the state `Set` only through the setter that stores the value"
)]
pub fn set_value<T>(value: Option<T>) -> T {
    value.expect("a builder in the state `Set` stores its value")
}

/// Returns `value` parsed into the type of `wire`, or the first error. After an error nothing is parsed.
#[doc(hidden)]
pub fn parse_unless_failed<T, V>(
    wire: &'static str,
    value: V,
    error: Option<BuildError>,
) -> (Option<T>, Option<BuildError>)
where
    V: TryInto<T>,
    V::Error: fmt::Display,
{
    if error.is_some() {
        return (None, error);
    }
    match crate::builder::parse_field(wire, value) {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e)),
    }
}
