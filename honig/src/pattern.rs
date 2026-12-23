//! `pattern` and `patternProperties`: ECMA-262 regular expressions with Unicode semantics as JSON Schema interprets
//! them.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use corvus_regex_ecma262::MatchError;
pub use corvus_regex_ecma262::{Error as RegexError, Regex};

/// The pattern of one check site, with its text. It is compiled on first use. Lookups after that need no lock.
#[derive(Debug)]
pub struct Pattern {
    text: &'static str,
    re: OnceLock<Option<Regex>>,
}

impl Pattern {
    /// Creates a pattern that compiles on first use, for a `static`.
    #[must_use]
    pub const fn new(text: &'static str) -> Self {
        Self { text, re: OnceLock::new() }
    }
}

/// Does `s` match `re`? A pattern that cannot compile matches nothing. Errors: why the match stopped before it had an
/// answer.
pub(crate) fn matches(re: &Pattern, s: &str) -> Result<bool, &'static str> {
    is_match(re.re.get_or_init(|| pattern_regex(re.text)).as_ref(), s)
}

/// Returns the text of `re`.
#[must_use]
pub const fn pattern_text(re: &Pattern) -> &'static str {
    re.text
}

/// Does `s` match `pattern`, a pattern known only at run time (schema fragments and `patternProperties`)? Each is
/// compiled once per pattern and thread and looked up without a lock.
///
/// # Errors
/// Why the match stopped before it had an answer.
pub fn pattern_matches_dyn(pattern: &str, s: &str) -> Result<bool, &'static str> {
    thread_local! {
        static CACHE: RefCell<BTreeMap<String, Option<Regex>>> = const { RefCell::new(BTreeMap::new()) };
    }
    CACHE.with_borrow_mut(|cache| {
        if let Some(re) = cache.get(pattern) {
            return is_match(re.as_ref(), s);
        }
        is_match(cache.entry(pattern.to_owned()).or_insert_with(|| pattern_regex(pattern)).as_ref(), s)
    })
}

/// Compiles `pattern` in Unicode mode (`u`), as JSON Schema asks.
///
/// # Errors
/// Why Unicode mode refuses it.
pub fn unicode_regex(pattern: &str) -> Result<Regex, RegexError> {
    Regex::new(pattern, "u")
}

/// Compiles `pattern` without Unicode mode, a mode that ECMA-262 5.1 does not have.
///
/// # Errors
/// Why it does not compile.
pub fn plain_regex(pattern: &str) -> Result<Regex, RegexError> {
    Regex::new(pattern, "")
}

/// Compiles `pattern` in Unicode mode, or else without it: OAS 2.0 and 3.0 ask for ECMA-262 5.1, which has no such mode.
#[must_use]
pub fn pattern_regex(pattern: &str) -> Option<Regex> {
    unicode_regex(pattern).or_else(|_| plain_regex(pattern)).ok()
}

/// A pattern that does not compile matches nothing: a value that it should judge is never accepted unchecked.
/// `generate` refuses such a pattern, so generated code never has one. Errors: why a match stopped at a limit.
fn is_match(re: Option<&Regex>, s: &str) -> Result<bool, &'static str> {
    let Some(re) = re else { return Ok(false) };
    let matched = match crate::pattern_time::limit() {
        Some(limit) => re.is_match_within(s, limit),
        None => re.is_match(s),
    };
    matched.map_err(|e| match e {
        MatchError::Time => "a pattern match ran past the `max_pattern_time` of the server",
        MatchError::Memory => "a pattern match needed more backtracking memory than its limit",
    })
}

/// Does the name `name` match `pattern`? Errors: the match stopped before it had an answer.
fn name_matches<E: serde::de::Error>(pattern: &str, name: &str) -> Result<bool, E> {
    pattern_matches_dyn(pattern, name).map_err(|why| crate::violation::fail(crate::Keyword::Pattern, why))
}

/// Returns the index of the first of `patterns` that `name` matches. Errors: a match stopped before it had an answer.
fn first_match<E: serde::de::Error>(patterns: &[&str], name: &str) -> Result<Option<usize>, E> {
    for (i, pattern) in patterns.iter().enumerate() {
        if name_matches(pattern, name)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Reads the undeclared names of a struct that `patterns[index]` matches, each value decoded as `T`.
///
/// A name that an earlier pattern matches too is checked here but kept by that pattern's map, so it is written once.
/// It is the `deserialize_with` of a flattened field of `patternProperties`.
///
/// # Errors
/// A value that a matching name has does not decode as `T`.
pub fn pattern_entries<'de, D, T>(d: D, patterns: &[&str], index: usize) -> Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    let mut out = BTreeMap::new();
    for (name, value) in names(d)? {
        if !name_matches(patterns[index], &name)? {
            continue;
        }
        let decoded: T = decode(&name, &value)?;
        if first_match(patterns, &name)? == Some(index) {
            out.insert(name, decoded);
        }
    }
    Ok(out)
}

/// Reads, from the undeclared names of a struct, those that no pattern of `patterns` matches: each value decodes as
/// `T` (`additionalProperties`).
///
/// # Errors
/// Such a value does not decode as `T`.
pub fn other_entries<'de, D, T>(d: D, patterns: &[&str]) -> Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    let mut out = BTreeMap::new();
    for (name, value) in names(d)? {
        if first_match(patterns, &name)?.is_none() {
            let decoded = decode(&name, &value)?;
            out.insert(name, decoded);
        }
    }
    Ok(out)
}

/// Refuses, from the undeclared names of a struct, one that no pattern of `patterns` matches
/// (`additionalProperties: false`).
///
/// # Errors
/// Such a name is present.
pub fn no_other_entries<'de, D: serde::Deserializer<'de>>(d: D, patterns: &[&str]) -> Result<Closed, D::Error> {
    for (name, _) in names(d)? {
        if first_match(patterns, &name)?.is_none() {
            return Err(crate::violation::fail(
                crate::Keyword::AdditionalProperties,
                format!("`{name}` is not allowed"),
            ));
        }
    }
    Ok(Closed)
}

/// Returns the value of the undeclared name `name` decoded as `T`. Errors: it does not decode, with the name.
fn decode<'de, T: serde::Deserialize<'de>, E: serde::de::Error>(
    name: &str,
    value: &crate::value::tagged::Content<'de>,
) -> Result<T, E> {
    value.decode_ref().map_err(|e| E::custom(format!("`{name}`: {e}")))
}

/// The names and values of the object that `d` decodes, each value buffered.
fn names<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<(String, crate::value::tagged::Content<'de>)>, D::Error> {
    struct Names;
    impl<'de> serde::de::Visitor<'de> for Names {
        type Value = Vec<(String, crate::value::tagged::Content<'de>)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = vec![];
            while let Some(entry) = map.next_entry()? {
                out.push(entry);
            }
            Ok(out)
        }
    }
    d.deserialize_map(Names)
}

/// A struct that refuses the names that none of its patterns matches: it stores none of them, and writes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Closed;

impl serde::Serialize for Closed {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serde::ser::SerializeMap::end(s.serialize_map(Some(0))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_pattern_matches_anywhere_and_one_that_does_not_compile_matches_nothing() {
        static RE: Pattern = Pattern::new("^[a-z]+$");
        assert_eq!((matches(&RE, "abc"), matches(&RE, "ABC")), (Ok(true), Ok(false)));
        assert_eq!(pattern_matches_dyn(r"[\-\_]", "_"), Ok(true), "plain ECMA-262 when Unicode mode refuses it");
        assert_eq!(pattern_matches_dyn("(", "anything"), Ok(false));
    }

    #[test]
    fn a_pattern_without_unicode_mode_counts_utf16_units() {
        // `\:` compiles only without Unicode mode, where `.` is one UTF-16 unit and an emoji is two.
        assert_eq!(pattern_matches_dyn(r"^a.b$|\:", "a😀b"), Ok(false));
        assert_eq!(pattern_matches_dyn(r"^a..b$|\:", "a😀b"), Ok(true));
    }

    /// Takes seconds without a limit: a backreference has no memo points.
    static SLOW: Pattern = Pattern::new(r"^(a+)+\1$");
    const SLOW_TEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaab";

    fn within_a_millisecond<T>(run: impl FnOnce() -> T) -> T {
        let start = std::time::Instant::now();
        let out = crate::block_on(crate::pattern_time::limited(Some(Duration::from_millis(1)), async { run() }));
        assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
        out
    }

    #[test]
    fn a_match_past_the_limit_refuses_its_value_at_its_pointer() {
        let checked = within_a_millisecond(|| {
            crate::checks::collect_violations(|out| {
                let sku = crate::checks::InstanceLocation::Key(&crate::checks::InstanceLocation::Root, "sku");
                crate::checks::check_pattern(out, &sku, &SLOW, SLOW_TEXT);
            })
        });
        let e = checked.unwrap_err().to_string();
        assert!(e.starts_with("/sku: ") && e.contains("max_pattern_time"), "{e}");
    }

    #[test]
    fn a_name_that_a_match_stopped_on_refuses_the_object() {
        let json = format!(r#"{{"{SLOW_TEXT}": 1}}"#);
        let closed =
            within_a_millisecond(|| no_other_entries(&mut serde_json::Deserializer::from_str(&json), &[r"^(a+)+\1$"]));
        assert!(closed.unwrap_err().to_string().contains("max_pattern_time"));
    }

    #[test]
    fn a_regex_compiles_in_unicode_mode_only() {
        let is_regex = |text| crate::checks::is_format(text, "regex");
        assert!(is_regex("^[a-z]+$") && is_regex(r"[\-_]"));
        assert!(!is_regex("(a") && !is_regex(r"[\-\_]") && !is_regex(r"\a"));
    }
}
