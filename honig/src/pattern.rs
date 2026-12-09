//! `pattern` and `patternProperties`: ECMA-262 regular expressions with Unicode semantics as JSON Schema interprets
//! them.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use corvus_regex_ecma262::{MatchError, Regex};

thread_local! {
    /// The time each match may take: the `max_pattern_time` of the server whose request the thread works on.
    static LIMIT: Cell<Option<Duration>> = const { Cell::new(None) };
    /// Why a match stopped before it had an answer, until the check that runs it refuses the value.
    static STOPPED: Cell<Option<MatchError>> = const { Cell::new(None) };
}

/// Runs `fut` with each pattern match it makes limited to `limit`.
#[cfg(feature = "server")]
pub(crate) async fn limited<F: Future>(limit: Option<Duration>, fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    std::future::poll_fn(|cx| {
        let outer = LIMIT.replace(limit);
        let polled = fut.as_mut().poll(cx);
        LIMIT.set(outer);
        polled
    })
    .await
}

/// Returns why a match stopped before it had an answer since the last call, and forgets it. A value with such a match
/// is refused: it is neither known to match nor known not to.
#[must_use]
pub(crate) fn stopped() -> Option<&'static str> {
    STOPPED.take().map(|e| match e {
        MatchError::Time => "a pattern match ran past the `max_pattern_time` of the server",
        MatchError::Memory => "a pattern match needed more backtracking memory than its limit",
    })
}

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

/// Does `s` match `re`? A pattern that cannot compile matches nothing.
#[must_use]
pub fn pattern_matches(re: &Pattern, s: &str) -> bool {
    is_match(re.re.get_or_init(|| compile(re.text)).as_ref(), s)
}

/// Returns the text of `re`.
#[must_use]
pub const fn pattern_text(re: &Pattern) -> &'static str {
    re.text
}

/// Returns [`pattern_matches`] for patterns known only at run time (schema fragments and `patternProperties`). Each is
/// compiled once per pattern and thread and looked up without a lock.
#[must_use]
pub fn pattern_matches_dyn(pattern: &str, s: &str) -> bool {
    thread_local! {
        static CACHE: RefCell<BTreeMap<String, Option<Regex>>> = const { RefCell::new(BTreeMap::new()) };
    }
    CACHE.with_borrow_mut(|cache| {
        if let Some(re) = cache.get(pattern) {
            return is_match(re.as_ref(), s);
        }
        is_match(cache.entry(pattern.to_owned()).or_insert_with(|| compile(pattern)).as_ref(), s)
    })
}

/// Returns whether `pattern` compiles as an ECMA-262 regular expression. JSON Schema patterns are ECMA-262 with
/// Unicode semantics (`u`). Some only compile without them, such as `[\-\_]` with escapes that Unicode mode forbids.
/// They are checked as plain ECMA-262. `generate` refuses any other pattern that only compiles that way, since it reads
/// another way there.
pub(crate) fn compiles(pattern: &str) -> bool {
    compile(pattern).is_some()
}

fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(pattern, "u").or_else(|_| Regex::new(pattern, "")).ok()
}

/// A pattern that does not compile matches nothing: a value that it should judge is never accepted unchecked.
/// `generate` refuses such a pattern, so generated code never has one. A match that stops at a limit is `false` and
/// leaves its reason for [`stopped`].
fn is_match(re: Option<&Regex>, s: &str) -> bool {
    let Some(re) = re else { return false };
    let matched = match LIMIT.get() {
        Some(limit) => re.is_match_within(s, limit),
        None => re.is_match(s),
    };
    matched.unwrap_or_else(|e| {
        STOPPED.set(Some(e));
        false
    })
}

/// Returns the error of a value whose names a match stopped on, or `Ok`.
fn names_checked<E: serde::de::Error>() -> Result<(), E> {
    stopped().map_or(Ok(()), |why| Err(crate::violation::fail(crate::Keyword::Pattern, why)))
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
        if !pattern_matches_dyn(patterns[index], &name) {
            continue;
        }
        let decoded: T = decode(&name, &value)?;
        if patterns.iter().position(|p| pattern_matches_dyn(p, &name)) == Some(index) {
            out.insert(name, decoded);
        }
    }
    names_checked()?;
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
        if !patterns.iter().any(|p| pattern_matches_dyn(p, &name)) {
            let decoded = decode(&name, &value)?;
            out.insert(name, decoded);
        }
    }
    names_checked()?;
    Ok(out)
}

/// Refuses, from the undeclared names of a struct, one that no pattern of `patterns` matches
/// (`additionalProperties: false`).
///
/// # Errors
/// Such a name is present.
pub fn no_other_entries<'de, D: serde::Deserializer<'de>>(d: D, patterns: &[&str]) -> Result<Closed, D::Error> {
    let unmatched = names(d)?.into_iter().find(|(name, _)| !patterns.iter().any(|p| pattern_matches_dyn(p, name)));
    names_checked()?;
    match unmatched {
        Some((name, _)) => {
            Err(crate::violation::fail(crate::Keyword::AdditionalProperties, format!("`{name}` is not allowed")))
        }
        None => Ok(Closed),
    }
}

/// Returns the value of the undeclared name `name` decoded as `T`. Errors: it does not decode, with the name.
fn decode<'de, T: serde::Deserialize<'de>, E: serde::de::Error>(
    name: &str,
    value: &crate::tagged::Content<'de>,
) -> Result<T, E> {
    value.decode_ref().map_err(|e| E::custom(format!("`{name}`: {e}")))
}

/// The names and values of the object that `d` decodes, each value buffered.
fn names<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<(String, crate::tagged::Content<'de>)>, D::Error> {
    struct Names;
    impl<'de> serde::de::Visitor<'de> for Names {
        type Value = Vec<(String, crate::tagged::Content<'de>)>;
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

    #[test]
    fn a_pattern_matches_anywhere_and_one_that_does_not_compile_matches_nothing() {
        static RE: Pattern = Pattern::new("^[a-z]+$");
        assert!(pattern_matches(&RE, "abc") && !pattern_matches(&RE, "ABC"));
        assert!(pattern_matches_dyn(r"[\-\_]", "_"), "plain ECMA-262 when Unicode mode refuses it");
        assert!(!pattern_matches_dyn("(", "anything"));
    }

    #[test]
    fn a_pattern_without_unicode_mode_counts_utf16_units() {
        // `\:` compiles only without Unicode mode, where `.` is one UTF-16 unit and an emoji is two.
        assert!(!pattern_matches_dyn(r"^a.b$|\:", "a😀b") && pattern_matches_dyn(r"^a..b$|\:", "a😀b"));
    }

    /// Takes seconds without a limit: a backreference has no memo points.
    #[cfg(feature = "server")]
    static SLOW: Pattern = Pattern::new(r"^(a+)+\1$");
    #[cfg(feature = "server")]
    const SLOW_TEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaab";

    #[cfg(feature = "server")]
    fn within_a_millisecond<T>(run: impl FnOnce() -> T) -> T {
        let start = std::time::Instant::now();
        let out = crate::block_on(limited(Some(Duration::from_millis(1)), async { run() }));
        assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
        out
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_match_past_the_limit_refuses_its_value() {
        let checked = within_a_millisecond(|| {
            crate::checks::collect_violations(|out| {
                crate::checks::check_pattern(out, &crate::checks::InstanceLocation::Root, &SLOW, SLOW_TEXT);
            })
        });
        let e = checked.unwrap_err().to_string();
        assert!(e.contains("max_pattern_time"), "{e}");
        assert_eq!(stopped(), None, "the refusal forgets the stop");
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_name_that_a_match_stopped_on_refuses_the_object() {
        let json = format!(r#"{{"{SLOW_TEXT}": 1}}"#);
        let closed =
            within_a_millisecond(|| no_other_entries(&mut serde_json::Deserializer::from_str(&json), &[r"^(a+)+\1$"]));
        assert!(closed.unwrap_err().to_string().contains("max_pattern_time"));
    }

    #[test]
    fn a_pattern_compiles_with_or_without_unicode() {
        assert!(compiles("^[a-z]+$") && compiles(r"[\-\_]"));
        assert!(!compiles("(a"));
    }
}
