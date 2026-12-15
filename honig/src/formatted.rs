//! The text of a string format that the crate has no library type for. Only text of that format becomes one:
//! `try_from`, `parse` and decoding refuse any other. `as_str` returns it.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::BuildError;
use crate::formats::Format;
use crate::formats::format;

/// The text of the format `F`. Only valid text is one.
///
/// It does not dereference to `str`: [`as_str`](Self::as_str) returns the text.
///
/// ```compile_fail
/// let id = honig::UuidStr::try_from("01234567-89ab-4def-8123-456789abcdef").unwrap();
/// let _: &str = &*id;
/// ```
pub struct Formatted<F>(String, PhantomData<F>);

impl<F> Formatted<F> {
    /// Returns the text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the text as a `String`.
    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl<F: Format> TryFrom<String> for Formatted<F> {
    type Error = BuildError;

    /// Errors: the text is not of the format.
    fn try_from(value: String) -> Result<Self, BuildError> {
        if crate::checks::is_format(&value, F::NAME) {
            Ok(Self(value, PhantomData))
        } else {
            Err(BuildError::value(crate::Keyword::Format, format!("is not a valid {}", F::NAME)))
        }
    }
}

impl<F: Format> TryFrom<&str> for Formatted<F> {
    type Error = BuildError;

    /// Errors: the text is not of the format.
    fn try_from(value: &str) -> Result<Self, BuildError> {
        Self::try_from(value.to_owned())
    }
}

impl<F: Format> FromStr for Formatted<F> {
    type Err = BuildError;

    fn from_str(s: &str) -> Result<Self, BuildError> {
        Self::try_from(s)
    }
}

impl<F> AsRef<str> for Formatted<F> {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl<F> Borrow<str> for Formatted<F> {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl<F> fmt::Display for Formatted<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

impl<F> fmt::Debug for Formatted<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl<F> Clone for Formatted<F> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}

impl<F> PartialEq for Formatted<F> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<F> Eq for Formatted<F> {}

impl<F> PartialOrd for Formatted<F> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<F> Ord for Formatted<F> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

impl<F> Hash for Formatted<F> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl<F> PartialEq<str> for Formatted<F> {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl<F> PartialEq<&str> for Formatted<F> {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl<F> From<Formatted<F>> for String {
    fn from(value: Formatted<F>) -> Self {
        value.0
    }
}

impl<F> Serialize for Formatted<F> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de, F: Format> Deserialize<'de> for Formatted<F> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::try_from(text).map_err(serde::de::Error::custom)
    }
}

/// `format: uuid` without the `uuid` crate.
pub type UuidStr = Formatted<format::Uuid>;
/// `format: date-time` without a date library.
pub type DateTimeStr = Formatted<format::DateTime>;
/// `format: date` without a date library.
pub type DateStr = Formatted<format::Date>;
/// `format: date-time-local` without a date library.
pub type DateTimeLocalStr = Formatted<format::DateTimeLocal>;
/// `format: time-local` without a date library.
pub type TimeLocalStr = Formatted<format::TimeLocal>;
/// `format: uri` without the `url` crate.
pub type UriStr = Formatted<format::Uri>;
/// `format: uri-reference`.
pub type UriReferenceStr = Formatted<format::UriReference>;
/// `format: iri`.
pub type IriStr = Formatted<format::Iri>;
/// `format: iri-reference`.
pub type IriReferenceStr = Formatted<format::IriReference>;
/// `format: ipv4-cidr` as its text.
pub type Ipv4CidrStr = Formatted<format::Ipv4Cidr>;
/// `format: ipv6-cidr` as its text.
pub type Ipv6CidrStr = Formatted<format::Ipv6Cidr>;
/// `format: email`. Parsing it needs the `idn` feature.
pub type EmailStr = Formatted<format::Email>;
/// `format: idn-email`. Parsing it needs the `idn` feature.
pub type IdnEmailStr = Formatted<format::IdnEmail>;
/// `format: hostname`. Parsing it needs the `idn` feature.
pub type HostnameStr = Formatted<format::Hostname>;
/// `format: idn-hostname`. Parsing it needs the `idn` feature.
pub type IdnHostnameStr = Formatted<format::IdnHostname>;
/// `{type: string, format: decimal}`: every digit, past what a decimal type supports.
///
/// Honig maps no decimal crate: `decimal` allows any number of digits, and a common decimal crate stores about 28
/// significant digits, so it would refuse values that the description declares valid. Calculate with a crate of your
/// choice, or map the format to a type of your own with the `formats` setting.
pub type DecimalStr = Formatted<format::Decimal>;
/// `{type: string, format: decimal128}`: a decimal that IEEE 754 decimal128 represents exactly, at most 34 significant
/// digits within its exponent range.
///
/// A common decimal crate stores about 28 significant digits, fewer than decimal128, so Honig maps none. See
/// [`DecimalStr`].
pub type Decimal128Str = Formatted<format::Decimal128>;
/// `format: http-date`.
pub type HttpDateStr = Formatted<format::HttpDate>;
/// `format: duration`: no std type represents `P1M`, a month has no fixed length.
///
/// It stays text with the feature `jiff` too: `jiff::Span` refuses `P99999Y` (at most 19998 years), accepts `-P1D`,
/// `PT0.5S` and `P1Y2W` that the format refuses, and writes `P0D` as `PT0S`. To calculate with a duration, parse its
/// text with `jiff::Span`.
pub type DurationStr = Formatted<format::Duration>;
/// `format: json-pointer`.
pub type JsonPointerStr = Formatted<format::JsonPointer>;
/// `format: relative-json-pointer`.
pub type RelativeJsonPointerStr = Formatted<format::RelativeJsonPointer>;
/// `format: regex`. Parsing it needs the `pattern` feature.
pub type RegexStr = Formatted<format::Regex>;
/// `format: uri-template`.
pub type UriTemplateStr = Formatted<format::UriTemplate>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_text_of_the_format_is_one() {
        let id = UuidStr::try_from("01234567-89ab-4def-8123-456789abcdef").expect("hyphenated");
        assert_eq!(id, "01234567-89ab-4def-8123-456789abcdef");
        assert_eq!(id.as_str().len(), 36);
        assert_eq!(
            UuidStr::try_from("{01234567-89ab-4def-8123-456789abcdef}"),
            Err(BuildError::value(crate::Keyword::Format, "is not a valid uuid".to_owned()))
        );
        assert!("P1M".parse::<DurationStr>().is_ok());
        assert!("1 month".parse::<DurationStr>().is_err());
    }

    #[test]
    fn decoding_checks_the_text_and_encoding_writes_it_back() {
        let day: DateStr = serde_json::from_str(r#""2024-06-19""#).expect("a date");
        assert_eq!(serde_json::to_string(&day).expect("encodes"), r#""2024-06-19""#);
        let err = serde_json::from_str::<DateStr>(r#""2024-6-19""#).expect_err("not a full-date");
        assert!(err.to_string().starts_with("is not a valid date"), "{err}");
    }

    /// The text is what each view of it gives: `as_ref`, `borrow`, `Display`, comparisons and the hash of a `str`.
    #[test]
    fn every_view_is_the_text() {
        use std::hash::BuildHasher as _;
        let (low, high) = ("01234567-89ab-4def-8123-456789abcdef", "11234567-89ab-4def-8123-456789abcdef");
        let id = UuidStr::try_from(low).expect("hyphenated");
        let other = UuidStr::try_from(high).expect("hyphenated");
        assert_eq!(AsRef::<str>::as_ref(&id), low);
        assert_eq!(Borrow::<str>::borrow(&id), low);
        assert_eq!(format!("{id:>38}"), format!("  {low}"));
        assert!(id < other);
        assert!(PartialEq::<str>::eq(&id, low));
        assert!(!PartialEq::<str>::eq(&id, high));
        assert_ne!(id, high);
        let state = std::hash::RandomState::new();
        assert_eq!(state.hash_one(&id), state.hash_one(low), "a set of them finds a `str`");
    }
}
