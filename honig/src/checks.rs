//! Schema constraints and the violations they report.

use crate::value::decimal::decimal128;
use std::fmt;

use serde::Serialize;
use serde_json::Value;

pub use crate::violation::{Keyword, Violation, fail};

#[cfg(feature = "idn")]
mod mail;

/// Where a value is in a request. It is a JSON pointer that is formatted only on a violation.
#[derive(Debug, Clone, Copy)]
pub enum InstanceLocation<'a> {
    /// The request itself (`""`).
    Root,
    /// A property, parameter location or name under a parent.
    Key(&'a Self, &'a str),
    /// An array position under a parent.
    Index(&'a Self, usize),
}

impl fmt::Display for InstanceLocation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root => Ok(()),
            Self::Key(parent, key) => write!(f, "{parent}/{}", key.replace('~', "~0").replace('/', "~1")),
            Self::Index(parent, i) => write!(f, "{parent}/{i}"),
        }
    }
}

/// Runs `checks` on a value of a checked type and returns its first violation as the error. Its message follows its
/// pointer when it is inside the value (`/2: at least 1 characters required, found 0`).
///
/// # Errors
///
/// `checks` records a violation.
pub fn collect_violations(checks: impl FnOnce(&mut Vec<Violation>)) -> Result<(), crate::BuildError> {
    let mut violations = Vec::new();
    checks(&mut violations);
    violations.into_iter().next().map_or(Ok(()), |v| Err(crate::BuildError::of(v)))
}

/// Encodes the object `v` with the property `property` set to `tag`: a variant of a tagged union whose struct does
/// not carry its tag.
///
/// # Errors
/// `v` does not encode.
pub fn serialize_tagged<T: Serialize + ?Sized, S: serde::Serializer>(
    v: &T,
    property: &str,
    tag: &str,
    s: S,
) -> Result<S::Ok, S::Error> {
    crate::value::member::WithMember { value: v, name: property, member: tag }.serialize(s)
}

/// Returns the error of a text that is none of `allowed`.
#[must_use]
pub fn not_one_of(allowed: &[&str]) -> crate::BuildError {
    let allowed: Vec<String> = allowed.iter().map(|a| format!("`{a}`")).collect();
    crate::BuildError::value(Keyword::Enum, format!("is not one of {}", allowed.join(", ")))
}

/// Records a violation. A trial asks only whether there is one: its location is left out.
pub fn violation(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    keyword: Keyword,
    message: impl Into<String>,
) {
    let location = if crate::value::tagged::in_trial() { String::new() } else { location.to_string() };
    out.push(Violation::new(location, keyword, message));
}

/// Records that the value at `location` did not decode: `prefix`, then the error `e`, with the keyword that `e` breaks.
/// An error that serde made itself, such as a wrong type, breaks `type`.
pub fn violation_of(out: &mut Vec<Violation>, location: &InstanceLocation<'_>, prefix: &str, e: impl fmt::Display) {
    let text = e.to_string();
    let keyword = crate::violation::keyword_of(&text);
    violation(out, location, keyword, format!("{prefix}{text}"));
}

/// Checks a string `format` the crate has no library type for: what parsing into that type would refuse.
///
/// Honig checks each format by its own grammar: `uuid`, the dates and times, `uri`, the CIDR blocks, `decimal`
/// and the rest. `regex` needs the feature `pattern`, and mail addresses and host names the feature `idn`. A format
/// that it does not know passes.
#[cfg_attr(
    feature = "idn",
    doc = "\nThose types are [`EmailStr`](crate::EmailStr) and [`HostnameStr`](crate::HostnameStr)."
)]
pub fn check_format(out: &mut Vec<Violation>, location: &InstanceLocation<'_>, value: &str, format: &str) {
    if !is_format(value, format) {
        violation(out, location, Keyword::Format, format!("is not a valid {format}"));
    }
}

/// Is `value` of `format` as [`check_format`] checks it? A format it does not know is.
pub(crate) fn is_format(value: &str, format: &str) -> bool {
    match format {
        "uuid" => uuid(value),
        "date" => crate::format_checks::is_date(value),
        "time" => crate::full_time::is_full_time(value),
        "time-local" => crate::format_checks::is_time_local(value),
        "date-time" => crate::format_checks::is_date_time(value),
        "date-time-local" => crate::format_checks::is_date_time_local(value),
        "ipv4" => crate::format_checks::is_ipv4(value),
        "ipv6" => crate::format_checks::is_ipv6(value),
        "decimal" => decimal(value),
        "decimal128" => decimal128(value).is_ok(),
        "http-date" => crate::http_date::is_http_date(value),
        "duration" => crate::duration::is_duration(value),
        "uri-reference" => crate::uri::is_reference(value, crate::uri::Chars::Uri, false),
        "iri" => crate::uri::is_reference(value, crate::uri::Chars::Iri, true),
        "iri-reference" => crate::uri::is_reference(value, crate::uri::Chars::Iri, false),
        "json-pointer" => crate::json_pointer::is_json_pointer(value),
        "relative-json-pointer" => crate::json_pointer::is_relative_json_pointer(value),
        "uri-template" => crate::uri_template::is_uri_template(value),
        // An ECMA-262 regular expression, as `pattern` compiles one.
        #[cfg(feature = "pattern")]
        "regex" => crate::pattern::compiles(value),
        // An absolute URI (RFC 3986): one with a scheme.
        "uri" => crate::uri::is_reference(value, crate::uri::Chars::Uri, true),
        #[cfg(feature = "idn")]
        "email" | "idn-email" | "hostname" | "idn-hostname" => mail::is(value, format),
        "ipv4-cidr" => cidr(value, crate::format_checks::is_ipv4, IPV4_BITS, IPV4_PREFIX_DIGITS),
        "ipv6-cidr" => cidr(value, crate::format_checks::is_ipv6, IPV6_BITS, IPV6_PREFIX_DIGITS),
        _ => true,
    }
}

/// The bits of an IPv4 address: the longest prefix of an `ipv4-cidr`.
const IPV4_BITS: u8 = 32;
/// The bits of an IPv6 address: the longest prefix of an `ipv6-cidr`.
const IPV6_BITS: u8 = 128;
/// The most digits of an IPv4 prefix length. A leading zero counts: `/08` is one, `/008` is not.
const IPV4_PREFIX_DIGITS: usize = 2;
/// The most digits of an IPv6 prefix length: `/000` is one, `/0128` is not.
const IPV6_PREFIX_DIGITS: usize = 3;

/// Is `value` a CIDR block: an `address`, a `/` and a prefix length of at most `digits` ASCII digits and at most
/// `bits`? The address is checked as `ipv4` and `ipv6` check one, which refuse a leading zero (`01.2.3.4`) and a `::`
/// that stands for no group (`1:2:3:4:5:6:7::8`). The prefix parses as the networking libraries parse it.
fn cidr(value: &str, address: fn(&str) -> bool, bits: u8, digits: usize) -> bool {
    let Some((a, prefix)) = value.split_once('/') else { return false };
    address(a)
        && (1..=digits).contains(&prefix.len())
        && crate::exact::all_digits(prefix)
        && prefix.parse::<u8>().is_ok_and(|p| p <= bits)
}

/// The length of a UUID's text (RFC 9562 section 4: 8-4-4-4-12 hex digits).
const UUID_LEN: usize = 36;

/// What each byte of a UUID's text must be: `-` at the hyphens, a hex digit elsewhere.
const UUID_SHAPE: [bool; UUID_LEN] = {
    let mut hyphen = [false; UUID_LEN];
    hyphen[8] = true;
    hyphen[13] = true;
    hyphen[18] = true;
    hyphen[23] = true;
    hyphen
};

/// Returns the hyphenated form of RFC 9562. Without hyphens, in braces or as a URN it is another form. Every byte is
/// checked, with no early exit, so the loop compiles to vector instructions.
fn uuid(s: &str) -> bool {
    s.len() == UUID_LEN
        && s.bytes()
            .zip(UUID_SHAPE)
            .fold(true, |ok, (b, hyphen)| ok & if hyphen { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// Returns an optional `-` and digits. Then optionally `.` and more digits.
fn decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (whole, fraction) = s.split_once('.').unwrap_or((s, "0"));
    crate::http_date::is_digits(whole) && crate::http_date::is_digits(fraction)
}

/// Checks that the decimal number `text` is one that IEEE 754 decimal128 represents exactly (`format: decimal128`).
pub fn check_decimal128(out: &mut Vec<Violation>, location: &InstanceLocation<'_>, text: &str) {
    if let Err(why) = decimal128(text) {
        violation(out, location, Keyword::Format, why);
    }
}

/// Records `message` at `location` unless `ok`.
pub fn record_unless(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    ok: bool,
    keyword: Keyword,
    message: &str,
) {
    if !ok {
        violation(out, location, keyword, message);
    }
}

/// Checks `required` of an object whose names `has` looks up: each of `names` is one of its properties.
pub fn check_required(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    has: impl Fn(&str) -> bool,
    names: &[&str],
) {
    for name in names.iter().filter(|name| !has(name)) {
        violation(out, &InstanceLocation::Key(location, name), Keyword::Required, "is required");
    }
}

/// What [`check_len`] counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    /// The characters of a text: `minLength` and `maxLength`.
    Characters,
    /// The items of an array: `minItems` and `maxItems`.
    Items,
    /// The members of an object: `minProperties` and `maxProperties`.
    Properties,
}

impl Counted {
    /// Returns the word for them and the keywords of their least and largest count.
    const fn parts(self) -> (&'static str, Keyword, Keyword) {
        match self {
            Self::Characters => ("characters", Keyword::MinLength, Keyword::MaxLength),
            Self::Items => ("items", Keyword::MinItems, Keyword::MaxItems),
            Self::Properties => ("properties", Keyword::MinProperties, Keyword::MaxProperties),
        }
    }
}

/// Checks `minLength`/`maxLength`, `minItems`/`maxItems`, `minProperties`/`maxProperties`.
pub fn check_len(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    len: usize,
    min: Option<u64>,
    max: Option<u64>,
    counted: Counted,
) {
    let (unit, least, most) = counted.parts();
    let len = u64::try_from(len).unwrap_or(u64::MAX);
    if let Some(m) = min.filter(|m| len < *m) {
        violation(out, location, least, format!("at least {m} {unit} required, found {len}"));
    }
    if let Some(m) = max.filter(|m| len > *m) {
        violation(out, location, most, format!("at most {m} {unit} allowed, found {len}"));
    }
}

/// A number as JSON has one. An integer always is one. A float is one only when it is finite.
pub trait JsonNumber {
    /// Is it a JSON number (RFC 8259 section 6)? `NaN` and the infinities are not.
    fn is_json_number(&self) -> bool;

    /// Is it a multiple of the decimal text `of`, decided without its own text? `None` when the text decides.
    fn multiple_of(&self, of: &str) -> Option<bool>;
}

macro_rules! json_number {
    ($($t:ty: $is:expr, $multiple:expr);* $(;)?) => {$(
        impl JsonNumber for $t {
            fn is_json_number(&self) -> bool {
                $is(self)
            }

            fn multiple_of(&self, of: &str) -> Option<bool> {
                $multiple(*self, of)
            }
        }
    )*};
}

/// An integer as an `i128`, which fits every one.
macro_rules! whole {
    ($t:ty) => {
        |n: $t, of: &str| crate::exact::int_is_multiple(i128::from(n), of)
    };
}

json_number!(
    i8: |_| true, whole!(i8);
    i16: |_| true, whole!(i16);
    i32: |_| true, whole!(i32);
    i64: |_| true, whole!(i64);
    u8: |_| true, whole!(u8);
    u16: |_| true, whole!(u16);
    u32: |_| true, whole!(u32);
    u64: |_| true, whole!(u64);
    f32: |n: &f32| n.is_finite(), |_, _| None;
    f64: |n: &f64| n.is_finite(), crate::exact::f64_is_multiple;
);

/// The bounds of a number: `minimum`, `maximum`, `exclusiveMinimum` and `exclusiveMaximum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds<T> {
    /// `minimum`
    pub min: Option<T>,
    /// `maximum`
    pub max: Option<T>,
    /// `exclusiveMinimum`
    pub exclusive_min: Option<T>,
    /// `exclusiveMaximum`
    pub exclusive_max: Option<T>,
}

impl<T> Bounds<T> {
    /// No bound: the start of `Bounds { max: Some(9), ..Bounds::NONE }`.
    pub const NONE: Self = Self { min: None, max: None, exclusive_min: None, exclusive_max: None };
}

/// Checks that the name `s` matches `re`, the one pattern of an object closed by `additionalProperties: false`.
#[cfg(feature = "pattern")]
pub fn check_closed_name(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    re: &crate::pattern::Pattern,
    s: &str,
) {
    match crate::pattern::matches(re, s) {
        Ok(true) => {}
        Ok(false) => violation(out, location, Keyword::AdditionalProperties, "is not allowed (additionalProperties)"),
        Err(why) => violation(out, location, Keyword::Pattern, why),
    }
}

/// Does `s` match `re`? A pattern that cannot compile matches nothing. A match that stops before it has an answer is
/// `false` and records why at `location`: its value is neither known to match nor known not to.
#[cfg(feature = "pattern")]
pub fn pattern_matches(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    re: &crate::pattern::Pattern,
    s: &str,
) -> bool {
    crate::pattern::matches(re, s).unwrap_or_else(|why| {
        violation(out, location, Keyword::Pattern, why);
        false
    })
}

/// Checks that `s` matches `re`, with the pattern in the message. `s` is a text or a format type.
#[cfg(feature = "pattern")]
pub fn check_pattern(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    re: &crate::pattern::Pattern,
    s: &(impl AsRef<str> + ?Sized),
) {
    match crate::pattern::matches(re, s.as_ref()) {
        Ok(true) => {}
        Ok(false) => {
            violation(
                out,
                location,
                Keyword::Pattern,
                format!("does not match `{}`", crate::pattern::pattern_text(re)),
            );
        }
        Err(why) => violation(out, location, Keyword::Pattern, why),
    }
}

/// Checks `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`.
pub fn check_range<T: PartialOrd + fmt::Display + Copy + JsonNumber>(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    v: T,
    bounds: Bounds<T>,
) {
    let Bounds { min, max, exclusive_min: xmin, exclusive_max: xmax } = bounds;
    // `NaN` compares false with every bound. An infinity passes the bound on its own side.
    if !v.is_json_number() {
        violation(out, location, Keyword::Type, "is not a number");
        return;
    }
    if let Some(m) = min.filter(|m| v < *m) {
        violation(out, location, Keyword::Minimum, format!("is less than the minimum {m}"));
    }
    if let Some(m) = max.filter(|m| v > *m) {
        violation(out, location, Keyword::Maximum, format!("is greater than the maximum {m}"));
    }
    if let Some(m) = xmin.filter(|m| v <= *m) {
        violation(out, location, Keyword::ExclusiveMinimum, format!("must be greater than {m}"));
    }
    if let Some(m) = xmax.filter(|m| v >= *m) {
        violation(out, location, Keyword::ExclusiveMaximum, format!("must be less than {m}"));
    }
}

/// Checks that the number `value` is a multiple of `of`, exactly: both are parsed as their decimal text.
///
/// An `f64` is its shortest text, the one that it decodes from. The text is in exponent form, so it fits on the stack:
/// `1e300` is five bytes and not 301.
pub fn check_multiple<T: fmt::LowerExp + JsonNumber + Copy>(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    value: T,
    of: &str,
) {
    if !value.is_json_number() {
        return;
    }
    match value.multiple_of(of) {
        Some(true) => {}
        Some(false) => violation(out, location, Keyword::MultipleOf, format!("is not a multiple of {of}")),
        None => {
            let mut text = StackText::default();
            if fmt::Write::write_fmt(&mut text, format_args!("{value:e}")).is_ok() {
                check_multiple_text(out, location, text.as_str(), of);
            } else {
                check_multiple_text(out, location, &format!("{value:e}"), of);
            }
        }
    }
}

/// Text on the stack, as long as the longest number in exponent form: `-9.223372036854775808e18` is 24 bytes and an
/// `f64` at most 24 too. Longer text fails to write.
#[derive(Default)]
struct StackText {
    bytes: [u8; 32],
    len: usize,
}

impl StackText {
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

impl fmt::Write for StackText {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len.checked_add(s.len()).filter(|end| *end <= self.bytes.len()).ok_or(fmt::Error)?;
        self.bytes[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// Checks that the decimal text `value` is a multiple of `of`, exactly. Text that is not decimal, or an `of` that is
/// not positive, is no multiple: validation refuses such an `of` before generation.
pub fn check_multiple_text(out: &mut Vec<Violation>, location: &InstanceLocation<'_>, value: &str, of: &str) {
    if !crate::exact::is_multiple(value, of).unwrap_or(false) {
        violation(out, location, Keyword::MultipleOf, format!("is not a multiple of {of}"));
    }
}

/// Checks `minimum`, `maximum`, `exclusiveMinimum` and `exclusiveMaximum` of the decimal text `value` exactly: a
/// decimal keeps more digits than an `f64` compares.
pub fn check_decimal_range(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    value: &str,
    bounds: Bounds<&str>,
) {
    use std::cmp::Ordering::{Greater, Less};
    let Bounds { min, max, exclusive_min: xmin, exclusive_max: xmax } = bounds;
    let cmp = |b: &str| crate::exact::compare(value, b);
    if let Some(m) = min.filter(|m| cmp(m) == Some(Less)) {
        violation(out, location, Keyword::Minimum, format!("is less than the minimum {m}"));
    }
    if let Some(m) = max.filter(|m| cmp(m) == Some(Greater)) {
        violation(out, location, Keyword::Maximum, format!("is greater than the maximum {m}"));
    }
    if let Some(m) = xmin.filter(|m| cmp(m) != Some(Greater)) {
        violation(out, location, Keyword::ExclusiveMinimum, format!("must be greater than {m}"));
    }
    if let Some(m) = xmax.filter(|m| cmp(m) != Some(Less)) {
        violation(out, location, Keyword::ExclusiveMaximum, format!("must be less than {m}"));
    }
}

/// Whether two of `items` are equal as JSON Schema compares instances.
///
/// The canonical JSON of each item is sorted. Then neighbours are compared. This is O(n log n). A comparison of every
/// pair would let one request array cost O(n^2).
pub fn has_duplicates<T: Serialize>(items: &[T]) -> bool {
    repeats(
        items
            .iter()
            .enumerate()
            // Never equal to another item: a key no JSON text starts with.
            .map(|(i, x)| unique_key(x).unwrap_or_else(|| ["\u{0}", itoa::Buffer::new().format(i)].concat()))
            .collect(),
    )
}

/// Whether two of `keys` are equal: sorted, then neighbours compared.
fn repeats(mut keys: Vec<String>) -> bool {
    keys.sort_unstable();
    keys.windows(2).any(|w| w.first() == w.last())
}

/// Returns the canonical JSON of `x`: equal for items that `uniqueItems` treats as equal. `None` when it does not
/// encode.
pub(crate) fn unique_key<T: Serialize>(x: &T) -> Option<String> {
    crate::value::json::to_value(x, false).ok().map(|v| crate::value::canonical::text(&v))
}

/// Returns the key of an item for `uniqueItems`: its [`fingerprint`](crate::value::canonical::fingerprint).
pub(crate) fn unique_fingerprint<T: Serialize>(x: &T) -> Option<u128> {
    crate::value::canonical::fingerprint(x)
}

/// Returns JSON Schema equality (2020-12 core 4.2.2): numbers by value, so `-2` equals `-2.0`. Objects ignore key
/// order.
#[must_use]
pub fn json_equal(a: &Value, b: &Value) -> bool {
    crate::value::canonical::text(a) == crate::value::canonical::text(b)
}

/// Returns [`json_equal`] of a buffered value and a JSON value.
#[must_use]
pub fn content_equal(a: &crate::value::tagged::Content<'_>, b: &Value) -> bool {
    crate::value::canonical::content_text(a) == crate::value::canonical::text(b)
}

/// Checks `uniqueItems`.
pub fn check_unique<T: Serialize>(out: &mut Vec<Violation>, location: &InstanceLocation<'_>, items: &[T]) {
    if has_duplicates(items) {
        violation(out, location, Keyword::UniqueItems, "items must be unique");
    }
}

/// Checks `uniqueItems` of the items of a buffered array, as [`check_unique`] does.
pub fn check_unique_content(
    out: &mut Vec<Violation>,
    location: &InstanceLocation<'_>,
    items: &[crate::value::tagged::Content<'_>],
) {
    if repeats(items.iter().map(crate::value::canonical::content_text).collect()) {
        violation(out, location, Keyword::UniqueItems, "items must be unique");
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "pattern")]
    #[test]
    fn a_pattern_names_itself_in_its_message() {
        static RE: crate::pattern::Pattern = crate::pattern::Pattern::new("^[a-z]+$");
        let mut out = vec![];
        super::check_pattern(&mut out, &super::InstanceLocation::Root, &RE, "ABC");
        assert_eq!(out.first().map(|v| v.message.as_str()), Some("does not match `^[a-z]+$`"));
    }

    #[test]
    fn nan_is_no_number_whatever_the_bounds() {
        let mut out = vec![];
        let root = &super::InstanceLocation::Root;
        super::check_range(
            &mut out,
            root,
            f64::NAN,
            super::Bounds { min: Some(0.0), max: Some(1.0), ..super::Bounds::NONE },
        );
        super::check_range(&mut out, root, f32::INFINITY, super::Bounds { min: Some(0.0), ..super::Bounds::NONE });
        super::check_range(&mut out, root, 5_u8, super::Bounds { min: Some(0), max: Some(5), ..super::Bounds::NONE });
        let messages: Vec<&str> = out.iter().map(|v| v.message.as_str()).collect();
        assert_eq!(messages, ["is not a number", "is not a number"]);
    }

    /// A buffered value equals a JSON value as two JSON values do: items in order, members in any.
    #[test]
    fn a_buffered_value_equals_by_json_equality() {
        use serde_json::json;
        let equal = |text: &str, v: &serde_json::Value| {
            let content: crate::value::tagged::Content<'_> = serde_json::from_str(text).unwrap();
            super::content_equal(&content, v)
        };
        assert!(equal(r#"{"b": [1, 23], "a": -2.0}"#, &json!({"a": -2, "b": [1, 23]})));
        assert!(!equal("[1, 23]", &json!([12, 3])) && !equal("[1, 2]", &json!([1])));
        assert!(!equal(r#"{"a": 1}"#, &json!({"a": 2})));
    }

    /// Each missing name is a violation at its own pointer, escaped as JSON Pointer escapes it.
    #[test]
    fn each_missing_name_is_required_at_its_pointer() {
        let mut out = vec![];
        let at = super::InstanceLocation::Index(&super::InstanceLocation::Root, 3);
        super::check_required(&mut out, &at, |n| n == "a", &["a", "b/c", "d~e"]);
        let found: Vec<(&str, &str)> = out.iter().map(|v| (v.instance_location.as_str(), v.message.as_str())).collect();
        assert_eq!(found, [("/3/b~1c", "is required"), ("/3/d~0e", "is required")]);
    }

    /// The messages that `check` records at the root.
    fn messages(check: impl FnOnce(&mut Vec<super::Violation>, &super::InstanceLocation<'_>)) -> Vec<String> {
        let mut out = vec![];
        check(&mut out, &super::InstanceLocation::Root);
        out.into_iter().map(|v| v.message).collect()
    }

    /// A length on a bound is within it. Each bound that it crosses is one violation in the unit of the value.
    #[test]
    fn a_length_crosses_only_its_own_bound() {
        let len = |len| messages(|out, at| super::check_len(out, at, len, Some(2), Some(4), super::Counted::Items));
        assert!(len(2).is_empty() && len(4).is_empty());
        assert_eq!(len(1), ["at least 2 items required, found 1"]);
        assert_eq!(len(5), ["at most 4 items allowed, found 5"]);
    }

    /// Buffered items are unique as JSON values are: `1` and `1.0` are one value, members in any order.
    #[test]
    fn buffered_items_are_unique_by_json_equality() {
        let unique = |text: &str| {
            let items: Vec<crate::value::tagged::Content<'_>> = serde_json::from_str(text).unwrap();
            messages(|out, at| super::check_unique_content(out, at, &items)).is_empty()
        };
        assert!(unique(r#"[1, 2, {"a": 1}]"#));
        assert!(!unique("[1, 1.0]"));
        assert!(!unique(r#"[{"a": 1, "b": 2}, {"b": 2, "a": 1}]"#));
    }

    /// An `f32` is a multiple by its decimal value, as its JSON text shows it: `0.3` is a multiple of `0.1`.
    #[test]
    fn an_f32_is_a_multiple_by_its_decimal_value() {
        let multiple = |value: f32, of| messages(|out, at| super::check_multiple(out, at, value, of));
        assert_eq!(multiple(0.3, "0.1"), Vec::<String>::new());
        assert_eq!(multiple(0.35, "0.1"), ["is not a multiple of 0.1"]);
        assert_eq!(multiple(f32::NAN, "0.1"), Vec::<String>::new(), "the range check refuses it");
    }

    /// A value outside an enum lists every allowed value in its order.
    #[test]
    fn a_value_outside_an_enum_lists_the_allowed_ones() {
        assert_eq!(super::not_one_of(&["jar", "comb"]).to_string(), "is not one of `jar`, `comb`");
    }

    #[test]
    fn floats_are_equal_by_value_also_beyond_the_integers() {
        use serde_json::json;
        assert!(super::json_equal(&json!(-0.0), &json!(0)));
        assert!(super::json_equal(&json!(3.0), &json!(3)));
        assert!(super::json_equal(&json!(1e20), &json!(100_000_000_000_000_000_000.0)));
        assert!(!super::json_equal(&json!(1e20), &json!(2e20)));
        assert!(!super::json_equal(&json!(0.5), &json!(0.25)));
    }

    #[test]
    fn unique_items_compares_whole_arrays() {
        use serde_json::json;
        let mut out = vec![];
        super::check_unique(
            &mut out,
            &super::InstanceLocation::Root,
            &[json!([1, 2]), json!([12]), json!({"a": 1, "b": 2})],
        );
        super::check_unique(
            &mut out,
            &super::InstanceLocation::Root,
            &[json!({"a": 1, "b": [1, 2]}), json!({"b": [1, 2], "a": 1.0})],
        );
        let messages: Vec<&str> = out.iter().map(|v| v.message.as_str()).collect();
        assert_eq!(messages, ["items must be unique"], "only the second list has a duplicate");
    }

    #[test]
    fn decimal128_holds_34_significant_digits_within_its_exponent_range() {
        for ok in [
            "0",
            "-0.000",
            "1.5",
            "1.50000",
            "1234567890123456789012345678901234",
            "1e6144",
            "9.999e6144",
            "1e-6176",
            "12E+3",
            "100000000000000000000000000000000000000000",
        ] {
            assert_eq!(super::decimal128(ok), Ok(()), "{ok}");
        }
        assert_eq!(
            super::decimal128("12345678901234567890123456789012345"),
            Err("has 35 significant digits, more than the 34 of decimal128".to_owned())
        );
        for out in ["1e6145", "1e-6177", "1e99999999999999999999"] {
            assert_eq!(super::decimal128(out), Err("is out of the range of decimal128".to_owned()), "{out}");
        }
        for not in ["", "-", ".5", "1.", "1e", "1e+", "+1", "1,5", "0x10"] {
            assert_eq!(super::decimal128(not), Err("is not a decimal".to_owned()), "{not:?}");
        }
        let mut out = vec![];
        super::check_decimal128(&mut out, &super::InstanceLocation::Root, "1e6145");
        assert_eq!(out[0].message, "is out of the range of decimal128");
    }

    #[test]
    fn check_records_its_message_only_when_not_ok() {
        let mut out = vec![];
        super::record_unless(&mut out, &super::InstanceLocation::Root, true, crate::Keyword::Pattern, "fine");
        super::record_unless(&mut out, &super::InstanceLocation::Root, false, crate::Keyword::Pattern, "must match ^a");
        let messages: Vec<&str> = out.iter().map(|v| v.message.as_str()).collect();
        assert_eq!(messages, ["must match ^a"]);
    }

    #[test]
    fn the_first_violation_is_the_error_with_its_pointer_and_keyword() {
        assert_eq!(super::collect_violations(|_| {}), Ok(()));
        let e = super::collect_violations(|out| {
            super::violation(
                out,
                &super::InstanceLocation::Index(&super::InstanceLocation::Root, 2),
                crate::Keyword::Format,
                "not a uuid",
            );
            super::violation(out, &super::InstanceLocation::Root, crate::Keyword::MinLength, "later");
        })
        .unwrap_err();
        assert_eq!((e.to_string().as_str(), e.violation().keyword), ("/2: not a uuid", crate::Keyword::Format));
    }

    #[test]
    fn formats_are_checked_by_name() {
        let wrong = |value: &str, format: &str| {
            let mut out = vec![];
            super::check_format(&mut out, &super::InstanceLocation::Root, value, format);
            !out.is_empty()
        };
        assert!(wrong("x", "ipv6") && !wrong("::1", "ipv6"));
        assert!(wrong("1.2.3", "ipv4") && !wrong("1.2.3.4", "ipv4"));
        assert!(wrong("x", "uri") && !wrong("https://example.com", "uri"));
        assert!(wrong("::1", "ipv6-cidr") && !wrong("::1/128", "ipv6-cidr"));
        #[cfg(feature = "idn")]
        {
            assert!(!wrong("ann@example.com", "email") && !wrong("\u{FC}@b\u{FC}cher.example", "idn-email"));
            assert!(wrong("b\u{FC}cher.example", "hostname") && !wrong("b\u{FC}cher.example", "idn-hostname"));
        }
    }

    /// The address of a CIDR block is checked as `ipv4` and `ipv6` check one, and its prefix length as digits within
    /// the address's bits.
    #[test]
    fn a_cidr_block_has_a_valid_address() {
        let wrong = |value: &str, format: &str| {
            let mut out = vec![];
            super::check_format(&mut out, &super::InstanceLocation::Root, value, format);
            !out.is_empty()
        };
        assert!(!wrong("192.168.0.0/24", "ipv4-cidr") && !wrong("0.0.0.0/0", "ipv4-cidr"));
        for octal in ["01.2.3.4/8", "192.168.000.0/24", "192.168.0.00/24"] {
            assert!(wrong(octal, "ipv4-cidr"), "{octal}: a leading zero parses as octal in some parsers");
        }
        assert!(!wrong("2001:db8::/32", "ipv6-cidr") && !wrong("::ffff:192.168.0.0/120", "ipv6-cidr"));
        for nine in ["1:2:3:4:5:6:7::8/64", "1:2:3:4::5:6:7:8/64", "::1:2:3:4:5:6:7:8/128"] {
            assert!(wrong(nine, "ipv6-cidr"), "{nine}: `::` stands for at least one group");
        }
        // The prefix length: digits within the bits of the address, as the `ipnet` crate parses them.
        for (block, format, ok) in [
            ("10.0.0.0/8", "ipv4-cidr", true),
            ("10.0.0.1/8", "ipv4-cidr", true),
            ("10.0.0.0/32", "ipv4-cidr", true),
            ("10.0.0.0/08", "ipv4-cidr", true),
            ("1.2.3.4/0", "ipv4-cidr", true),
            ("10.0.0.0/33", "ipv4-cidr", false),
            ("10.0.0.0/+8", "ipv4-cidr", false),
            ("10.0.0.0/", "ipv4-cidr", false),
            ("10.0.0.0", "ipv4-cidr", false),
            ("10.0.0.0/8/8", "ipv4-cidr", false),
            ("10.0.0.0/ 8", "ipv4-cidr", false),
            ("10.0.0.0/008", "ipv4-cidr", false),
            ("::1/128", "ipv6-cidr", true),
            ("::/0", "ipv6-cidr", true),
            ("::/00", "ipv6-cidr", true),
            ("::1/129", "ipv6-cidr", false),
            ("::1/0128", "ipv6-cidr", false),
            ("x", "ipv6-cidr", false),
        ] {
            assert_eq!(!wrong(block, format), ok, "{block} as {format}");
        }
    }

    /// An exclusive bound refuses the bound itself.
    #[test]
    fn an_exclusive_bound_refuses_itself() {
        let root = &super::InstanceLocation::Root;
        let bounds = super::Bounds { exclusive_min: Some(1), ..super::Bounds::NONE };
        let messages = |v: i64| {
            let mut out = vec![];
            super::check_range(&mut out, root, v, bounds);
            out.into_iter().map(|v| v.message).collect::<Vec<_>>()
        };
        assert_eq!(messages(1), ["must be greater than 1"]);
        assert!(messages(2).is_empty());
    }
}
