//! What generated builders share. A setter accepts anything that parses into the type of its field. A value that does
//! not parse is kept as the first error, and `build` returns it. So a chain of setters needs one `?` and not one per
//! field.

use std::fmt;

use crate::violation::{Keyword, Violation};

/// A value that its schema refuses: the field of a builder whose value did not parse, or a rule of the whole
/// value. It contains one [`Violation`], as a refused request does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError(Violation);

impl BuildError {
    /// Returns the error of a built value that breaks a rule of its whole schema (`if`/`then`, `not`, ...). Its path is
    /// empty.
    #[must_use]
    #[doc(hidden)]
    pub fn value(keyword: Keyword, message: String) -> Self {
        Self::of(Violation::new(String::new(), keyword, message))
    }

    /// Returns the error of `violation`. This thread records its keyword, which serde does not carry.
    pub(crate) fn of(violation: Violation) -> Self {
        let e = Self(violation);
        crate::violation::record(e.0.keyword, e.to_string());
        e
    }

    /// Returns where and why: the path is a JSON pointer into the value (`/age`), empty for a rule of the whole value.
    #[must_use]
    pub const fn violation(&self) -> &Violation {
        &self.0
    }
}

impl From<BuildError> for Violation {
    fn from(e: BuildError) -> Self {
        e.0
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Violation { instance_location, message, .. } = &self.0;
        if instance_location.is_empty() {
            return f.write_str(message);
        }
        write!(f, "{instance_location}: {message}")
    }
}

impl std::error::Error for BuildError {}

/// Returns `value` parsed into the type of `field`.
///
/// # Errors
///
/// The value does not parse: the error points to the field.
pub fn parse_field<F, V>(field: &'static str, value: V) -> Result<F, BuildError>
where
    V: TryInto<F>,
    V::Error: fmt::Display,
{
    value.try_into().map_err(|e| {
        let path = format!("/{}", field.replace('~', "~0").replace('/', "~1"));
        let message = e.to_string();
        let keyword = crate::violation::keyword_of(&message);
        BuildError::of(Violation::new(path, keyword, message))
    })
}

/// Builds a `T` one field at a time and keeps the first field that does not parse.
#[derive(Debug)]
#[must_use = "a builder does nothing until `build`"]
pub struct Builder<T>(Result<T, BuildError>);

impl<T> Builder<T> {
    /// Starts from what `start` returns: the value made from its required fields, or the first that did not parse.
    pub fn start(start: impl FnOnce() -> Result<T, BuildError>) -> Self {
        Self(start())
    }

    /// Sets `field` through `put` once `value` parses. After an error it does nothing: the first error stays.
    pub fn set<F, V>(self, name: &'static str, value: V, put: impl FnOnce(&mut T, F)) -> Self
    where
        V: TryInto<F>,
        V::Error: fmt::Display,
    {
        let Ok(mut built) = self.0 else { return self };
        match parse_field(name, value) {
            Ok(v) => {
                put(&mut built, v);
                Self(Ok(built))
            }
            Err(e) => Self(Err(e)),
        }
    }

    /// Returns the value.
    ///
    /// # Errors
    ///
    /// The first field whose value did not parse.
    pub fn build(self) -> Result<T, BuildError> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq)]
    struct Pair {
        a: u8,
        b: u8,
    }

    #[test]
    fn the_first_field_that_does_not_convert_is_the_error() {
        let ok = Builder::start(|| Ok(Pair::default())).set("a", 1_i64, |p, v| p.a = v).set("b", 2_i64, |p, v| p.b = v);
        assert_eq!(ok.build(), Ok(Pair { a: 1, b: 2 }));
        let overflowing =
            Builder::start(|| Ok(Pair::default())).set("a", 300_i64, |p, v| p.a = v).set("b", -1_i64, |p, v| p.b = v);
        let err = overflowing.build().expect_err("300 is past u8");
        assert_eq!(err.violation().instance_location, "/a");
        assert_eq!(err.to_string(), format!("/a: {}", u8::try_from(300_i64).expect_err("past u8")));
    }

    #[test]
    fn a_rule_of_the_whole_value_has_an_empty_path() {
        let err = BuildError::value(Keyword::Required, "`customs` is required".to_owned());
        assert_eq!(
            (err.violation().instance_location.as_str(), err.to_string()),
            ("", "`customs` is required".to_owned())
        );
    }

    #[test]
    fn a_required_field_that_does_not_convert_skips_the_setters() {
        let start = || Ok(Pair { a: parse_field("a", 256_i64)?, b: 0 });
        let err = Builder::start(start).set("b", 1_i64, |p, v| p.b = v).build().expect_err("256 is past u8");
        assert_eq!(err.violation().instance_location, "/a");
    }
}
