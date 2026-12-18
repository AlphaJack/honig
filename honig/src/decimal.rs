//! `type: number, format: decimal` (and `decimal128`) exact from end to end.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};

/// The raw value of `serde_json` asked for by name. It gives the number as written and not as an `f64`.
use crate::raw_value::RAW_VALUE as RAW;

/// A JSON number kept as its digits (`type: number, format: decimal`). `12345678901234567.89` arrives and leaves
/// as written. An `f64` rounds it.
///
/// Exact in JSON bodies, parameters, form and multipart fields and `oneOf` branches with or without the
/// discriminator first. It rounds only in the `Other` of a union. That is a value that no branch accepts. It is kept
/// as a `serde_json::Value`. For arithmetic parse [`Decimal::as_str`] into the decimal type of your choice. Parse
/// its text back with `parse`.
///
/// Two values are equal when their numbers are, as `uniqueItems` says: `1.0 == 1`. Each keeps its own text.
#[derive(Debug, Clone)]
pub struct Decimal(String);

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        crate::exact::compare(&self.0, &other.0).map_or(self.0 == other.0, std::cmp::Ordering::is_eq)
    }
}

impl Eq for Decimal {}

impl std::hash::Hash for Decimal {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        crate::exact::hash(&self.0, state);
    }
}

impl Decimal {
    /// Returns the digits as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the nearest `f64` for comparisons that do not need every digit.
    #[must_use]
    pub fn as_f64(&self) -> f64 {
        self.0.parse().unwrap_or(f64::NAN)
    }

    /// Creates the decimal nearest an `f64`. `None` for `NaN` and the infinities because they are no JSON number.
    #[must_use]
    pub fn from_f64(f: f64) -> Option<Self> {
        serde_json::Number::from_f64(f).map(|n| Self(n.to_string()))
    }
}

impl Default for Decimal {
    /// Returns zero.
    fn default() -> Self {
        Self("0".into())
    }
}

/// Returns JSON number syntax (RFC 8259 section 6): `-`, digits without a leading zero, a fraction and an exponent.
pub(crate) fn is_json_number(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    let int_start = i;
    let int = digits(&mut i);
    if int == 0 || (int > 1 && b[int_start] == b'0') {
        return false;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return false;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

impl FromStr for Decimal {
    type Err = crate::BuildError;
    fn from_str(s: &str) -> Result<Self, crate::BuildError> {
        if is_json_number(s) {
            Ok(Self(s.to_owned()))
        } else {
            Err(crate::BuildError::value(crate::Keyword::Type, "is not a decimal number".to_owned()))
        }
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<i64> for Decimal {
    fn from(n: i64) -> Self {
        Self(n.to_string())
    }
}

impl From<u64> for Decimal {
    fn from(n: u64) -> Self {
        Self(n.to_string())
    }
}

impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // serde_json writes a raw value as it is with the digits unrounded. Other serializers see a string.
        serde_json::value::RawValue::from_string(self.0.clone()).map_err(serde::ser::Error::custom)?.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_newtype_struct(RAW, DecimalVisitor)
    }
}

struct DecimalVisitor;

impl<'de> Visitor<'de> for DecimalVisitor {
    type Value = Decimal;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a decimal number")
    }

    // serde_json asked for the raw text gives a one-entry map that contains the number as written.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Decimal, A::Error> {
        let Some((_, raw)) = map.next_entry::<String, String>()? else { return Err(de::Error::custom("no number")) };
        // From a `serde_json::Value` that contains text (a parameter parsed from a query string) the raw JSON is a
        // string.
        let text = if raw.starts_with('"') {
            crate::json::from_slice::<String>(raw.as_bytes()).map_err(de::Error::custom)?
        } else {
            raw
        };
        text.parse().map_err(de::Error::custom)
    }

    // Any other deserializer: what it decoded.
    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Decimal, D::Error> {
        d.deserialize_any(self)
    }

    fn visit_i64<E: de::Error>(self, n: i64) -> Result<Decimal, E> {
        Ok(Decimal::from(n))
    }

    fn visit_u64<E: de::Error>(self, n: u64) -> Result<Decimal, E> {
        Ok(Decimal::from(n))
    }

    fn visit_f64<E: de::Error>(self, n: f64) -> Result<Decimal, E> {
        Decimal::from_f64(n).ok_or_else(|| de::Error::custom(format!("{n} is not a JSON number")))
    }

    // A number written as text such as a query, path, header or form value.
    fn visit_str<E: de::Error>(self, s: &str) -> Result<Decimal, E> {
        s.parse().map_err(E::custom)
    }
}

/// The significant digits that IEEE 754 decimal128 represents.
const DECIMAL128_DIGITS: usize = 34;
/// The smallest exponent of the last digit that decimal128 represents: its smallest value is `1e-6176`.
const DECIMAL128_MIN_EXPONENT: i64 = -6176;
/// The largest exponent of the first digit that decimal128 represents: its largest values are below `1e6145`.
const DECIMAL128_MAX_EXPONENT: i64 = 6144;

/// Checks that `s` is a decimal number that IEEE 754 decimal128 represents exactly: an optional `-`, digits with an
/// optional fraction and an optional exponent, at most 34 significant digits, within its exponent range. Zeros before
/// the first and after the last nonzero digit are not significant: `1.50000` counts as `1.5`.
///
/// # Errors
///
/// Why it does not fit.
pub(crate) fn decimal128(s: &str) -> Result<(), String> {
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((w, f)) if !f.is_empty() => (w, f),
        Some(_) => return Err("is not a decimal".to_owned()),
        None => (mantissa, ""),
    };
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    if whole.is_empty() || !digits(whole) || !digits(fraction) || exponent_digits.is_empty() || !digits(exponent_digits)
    {
        return Err("is not a decimal".to_owned());
    }
    let all = format!("{whole}{fraction}");
    let significant = all.trim_start_matches('0');
    let trimmed = significant.trim_end_matches('0');
    if trimmed.is_empty() {
        return Ok(());
    }
    // An exponent too long for an `i64` is far out of range either way.
    let Ok(exponent) = exponent.strip_prefix('+').unwrap_or(exponent).parse::<i64>() else {
        return Err("is out of the range of decimal128".to_owned());
    };
    let count = crate::exact::signed;
    // The exponent of the last significant digit, and of the first.
    let last = exponent.saturating_sub(count(fraction.len())).saturating_add(count(significant.len() - trimmed.len()));
    let first = last.saturating_add(count(trimmed.len()) - 1);
    if trimmed.len() > DECIMAL128_DIGITS {
        return Err(format!(
            "has {} significant digits, more than the {DECIMAL128_DIGITS} of decimal128",
            trimmed.len()
        ));
    }
    if last < DECIMAL128_MIN_EXPONENT || first > DECIMAL128_MAX_EXPONENT {
        return Err("is out of the range of decimal128".to_owned());
    }
    Ok(())
}

/// A JSON number that IEEE 754 decimal128 represents exactly (`type: number, format: decimal128`): at most 34
/// significant digits within its exponent range.
///
/// It keeps its digits as written, as [`Decimal`] does. Building one with `parse` or `try_from` and decoding one check
/// the limits, so every value of it is in range.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Decimal128(Decimal);

impl Decimal128 {
    /// Returns the digits as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl AsRef<Decimal> for Decimal128 {
    fn as_ref(&self) -> &Decimal {
        &self.0
    }
}

impl TryFrom<Decimal> for Decimal128 {
    type Error = crate::BuildError;
    fn try_from(d: Decimal) -> Result<Self, crate::BuildError> {
        match decimal128(d.as_str()) {
            Ok(()) => Ok(Self(d)),
            Err(why) => Err(crate::BuildError::value(crate::Keyword::Format, format!("the number {why}"))),
        }
    }
}

impl FromStr for Decimal128 {
    type Err = crate::BuildError;
    fn from_str(s: &str) -> Result<Self, crate::BuildError> {
        Self::try_from(s.parse::<Decimal>()?)
    }
}

impl From<Decimal128> for Decimal {
    fn from(d: Decimal128) -> Self {
        d.0
    }
}

impl From<i64> for Decimal128 {
    /// An `i64` has at most 19 digits: decimal128 represents each.
    fn from(n: i64) -> Self {
        Self(n.into())
    }
}

impl From<u64> for Decimal128 {
    /// A `u64` has at most 20 digits: decimal128 represents each.
    fn from(n: u64) -> Self {
        Self(n.into())
    }
}

impl fmt::Display for Decimal128 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl Serialize for Decimal128 {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Decimal128 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::try_from(Decimal::deserialize(d)?).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Decimal128` gives back the number it holds.
    #[test]
    fn a_decimal_128_gives_back_its_number() {
        let price: Decimal128 = "12.50".parse().unwrap();
        assert_eq!(Decimal::from(price).as_str(), "12.50");
    }

    /// Equal numbers are equal and hash the same whatever their text, so a set agrees with `uniqueItems`.
    #[test]
    #[expect(clippy::disallowed_types, reason = "the test is about `Hash`")]
    fn equal_numbers_are_one_decimal() {
        let set: std::collections::HashSet<Decimal> =
            ["1", "1.0", "10e-1", "0.15e1", "1.5", "-0", "0.00"].iter().map(|t| t.parse().unwrap()).collect();
        assert_eq!(set.len(), 3);
        assert_eq!("1.0".parse::<Decimal>().unwrap().as_str(), "1.0");
        assert_ne!("1".parse::<Decimal>().unwrap(), "-1".parse::<Decimal>().unwrap());
    }

    /// Parsing fails with the error that every way of building a value fails with.
    #[test]
    fn a_decimal_that_does_not_parse_is_a_build_error() {
        let parse = |s: &str| -> Result<Decimal, crate::BuildError> { s.parse() };
        assert!(parse("1.50").is_ok());
        assert_eq!(parse("x").unwrap_err().to_string(), "is not a decimal number");
    }

    const WIDE: &str = "12345678901234567.89";

    /// A decimal128 number keeps every digit and refuses one that decimal128 does not represent, however it is built.
    #[test]
    fn a_decimal128_holds_to_its_limits() {
        let at_most = "1234567890123456789012345678901234";
        let past = "123456789012345678901234567890123456789";
        let decoded: Decimal128 = serde_json::from_str(at_most).unwrap();
        assert_eq!((decoded.as_str(), serde_json::to_string(&decoded).unwrap().as_str()), (at_most, at_most));
        let refused = serde_json::from_str::<Decimal128>(past).unwrap_err().to_string();
        assert!(refused.contains("39 significant digits") && !refused.contains(past), "{refused}");
        assert!(past.parse::<Decimal128>().is_err());
        assert!(Decimal128::try_from(past.parse::<Decimal>().unwrap()).is_err());
        assert!(at_most.parse::<Decimal128>().is_ok());
    }

    #[test]
    fn every_digit_survives_a_json_body() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Price {
            amount: Decimal,
            all: Vec<Decimal>,
        }
        let text = format!(r#"{{"amount":{WIDE},"all":[0.1,1e400,{WIDE}]}}"#);
        let p: Price = serde_json::from_str(&text).unwrap();
        assert_eq!(p.amount.as_str(), WIDE);
        assert_eq!(p.all.iter().map(Decimal::as_str).collect::<Vec<_>>(), ["0.1", "1e400", WIDE]);
        assert_eq!(serde_json::to_string(&p).unwrap(), text, "written back as it came");
    }

    #[test]
    fn text_is_json_number_syntax_only() {
        let from_text: Decimal = serde_json::from_value(serde_json::json!(WIDE)).unwrap();
        assert_eq!(from_text.as_str(), WIDE);
        for valid in ["0", "-0.5", "1E+3", "12.000"] {
            assert!(valid.parse::<Decimal>().is_ok(), "{valid}");
        }
        for invalid in ["", "abc", "+1", "01", "1.", ".5", "NaN", "inf", "1e", "1.2.3", " 1", "1 "] {
            assert!(invalid.parse::<Decimal>().is_err(), "{invalid}");
        }
    }

    #[test]
    fn integers_are_decimals_as_written() {
        use serde::de::IntoDeserializer;
        assert_eq!((Decimal::from(-5_i64).to_string(), Decimal::from(5_u64).to_string()), ("-5".into(), "5".into()));
        let read = Decimal::deserialize(IntoDeserializer::<de::value::Error>::into_deserializer(-7_i64));
        assert_eq!(read.map(|d| d.to_string()), Ok("-7".to_owned()));
        assert_eq!("x".parse::<Decimal>().unwrap_err().to_string(), "is not a decimal number");
    }

    /// Text of an exponent past `i64` is equal to itself, by its text.
    #[test]
    fn a_number_past_the_exponents_equals_its_text() {
        let huge: Decimal = "1e99999999999999999999".parse().unwrap();
        assert_eq!(huge, huge.clone());
    }

    /// Different numbers hash apart.
    #[test]
    fn different_numbers_hash_apart() {
        use std::hash::BuildHasher as _;
        let state = std::hash::RandomState::new();
        let hash = |text: &str| state.hash_one(text.parse::<Decimal>().unwrap());
        assert_ne!(hash("1"), hash("2"));
    }

    #[test]
    fn a_decimal_reads_as_its_f64() {
        assert!(("1.5".parse::<Decimal>().unwrap().as_f64() - 1.5).abs() < f64::EPSILON);
    }

    /// A `u64` that a deserializer gives is a decimal of its digits.
    #[test]
    fn a_u64_is_its_digits() {
        use serde::de::IntoDeserializer;
        let read = Decimal::deserialize(IntoDeserializer::<de::value::Error>::into_deserializer(5_u64));
        assert_eq!(read.map(|d| d.to_string()), Ok("5".to_owned()));
        assert_eq!(AsRef::<Decimal>::as_ref(&Decimal128::from(7_u64)).as_str(), "7");
    }
}
