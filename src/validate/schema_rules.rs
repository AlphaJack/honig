//! Rules for a schema that cannot be what its author meant.

use honig::__private::{RegexError, is_digits, plain_regex, unicode_regex};
use serde_json::Value;

use crate::json::{Fields, Keyword, Pointer};

/// Returns (pointer, message) for each schema of `root` that cannot be what its author meant: bounds that no value
/// meets, an `enum` or `const` value that its `type` refuses.
pub(crate) fn errors(root: &Value) -> Vec<(Pointer, String)> {
    let mut out = super::unsatisfiable::found(root);
    out.extend(super::enum_type::found(root));
    out
}

/// Returns (pointer, message) for each pattern of `root` that Unicode mode, which JSON Schema asks for, refuses.
pub(crate) fn pattern_errors(root: &Value) -> Vec<(Pointer, String)> {
    crate::walk::findings(root, patterns)
}

/// Returns why Unicode mode refuses `pattern`. `None` when it compiles.
fn pattern_error(pattern: &str) -> Option<String> {
    let unicode = unicode_regex(pattern).err()?;
    match plain_regex(pattern) {
        Err(e @ RegexError::TooLarge(_)) => {
            return Some(format!("is too large for Honig's regular expression engine: {e}"));
        }
        Err(e) => return Some(format!("is not an ECMA-262 regular expression ({e})")),
        Ok(_) => {}
    }
    let plain = without_needless_escapes(pattern);
    if unicode_regex(&plain).is_ok() {
        return Some(format!("escapes a character that needs no escape. Write it as `{plain}`"));
    }
    let differs = differs(pattern).unwrap_or_else(|| format!("Unicode mode refuses it ({unicode})"));
    Some(format!("reads another way without Unicode mode, the only mode that compiles it: {differs}"))
}

/// The longest escape of ECMA-262.
const LONGEST_ESCAPE: &str = r"\u{10FFFF}";

/// The characters that Unicode mode lets a `\` escape.
const SYNTAX: &str = r"^$\.*+?()[]{}|/";

/// Returns `pattern` with the `\` dropped before each character that needs none, except a letter or a digit. The `\` of
/// `[\-]` and `{1\,2}` stays: without it they are a range and a quantifier.
fn without_needless_escapes(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    let mut class = false;
    // Whether the text so far ends in an open quantifier, such as `{1`.
    let mut quantifier = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(next) = chars.next() else { break };
                let needed = match next {
                    '-' => class,
                    ',' => quantifier,
                    _ => next.is_alphanumeric() || SYNTAX.contains(next),
                };
                if needed {
                    out.push(c);
                }
                out.push(next);
                quantifier = false;
                continue;
            }
            '[' => class = true,
            ']' => class = false,
            _ => {}
        }
        quantifier = !class && (c == '{' || quantifier && c.is_ascii_digit());
        out.push(c);
    }
    out
}

/// Returns the first part of `pattern` that Unicode mode refuses and that means another thing without it: an escape
/// of a letter that is no ECMA-262 escape, a property that ECMA-262 lacks, or a brace that starts no quantifier.
fn differs(pattern: &str) -> Option<String> {
    let compiles = |part: &str| unicode_regex(part).is_ok();
    let mut chars = pattern.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                let Some((_, next)) = chars.next() else { break };
                let rest = pattern.get(i..).unwrap_or_default();
                if matches!(next, 'p' | 'P') && rest.get(2..).is_some_and(|r| r.starts_with('{')) {
                    let part = rest.find('}').and_then(|end| rest.get(..=end)).unwrap_or(rest);
                    if !compiles(part) {
                        return Some(format!(
                            "`{part}` is no property of ECMA-262, and without it `\\{next}` is the letter `{next}`"
                        ));
                    }
                } else if next.is_ascii_alphanumeric() {
                    let ends = rest.char_indices().map(|(at, _)| at).chain([rest.len()]);
                    let lengths = ends.skip(2).take_while(|&at| at <= LONGEST_ESCAPE.len());
                    if !lengths.filter_map(|at| rest.get(..at)).any(compiles) {
                        return Some(format!(
                            "`\\{next}` is no escape of ECMA-262, and without it `\\{next}` is the letter `{next}`"
                        ));
                    }
                }
            }
            '{' => {
                let rest = pattern.get(i..).unwrap_or_default();
                let part = rest.find('}').and_then(|end| rest.get(..=end)).unwrap_or("{");
                let bounds = part.trim_start_matches('{').trim_end_matches('}');
                let (min, max) = bounds.split_once(',').unwrap_or((bounds, ""));
                if !(is_digits(min) && (max.is_empty() || is_digits(max))) {
                    return Some(format!("`{part}` is no quantifier, and without it `{part}` is literal text"));
                }
            }
            _ => {}
        }
    }
    None
}

/// Pushes each `pattern` and `patternProperties` key of `s` that Unicode mode refuses: a type that claims a pattern it
/// cannot check would accept every value.
fn patterns(s: &crate::walk::Obj, ptr: &Pointer, out: &mut Vec<(Pointer, String)>) {
    let own = s
        .keyword(Keyword::Pattern)
        .and_then(Value::as_str)
        .map(|p| (crate::json::join(ptr, Keyword::Pattern.as_str()), p));
    let keys =
        s.keyword(Keyword::PatternProperties).and_then(Value::as_object).into_iter().flat_map(serde_json::Map::keys);
    let keys =
        keys.map(|p| (crate::json::join(&crate::json::join(ptr, Keyword::PatternProperties.as_str()), p), p.as_str()));
    for (at, p) in own.into_iter().chain(keys) {
        if let Some(e) = pattern_error(p) {
            out.push((at, format!("pattern `{p}` {e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `\` that keeps `-` from forming a range and `,` from forming a quantifier stays. An escape that ECMA-262 has
    /// and a quantifier without a maximum mean the same in Unicode mode.
    #[test]
    fn needed_escapes_and_open_quantifiers_are_kept() {
        assert_eq!(without_needless_escapes(r"[A\-Z]\-\#\ {1\,2}\,"), r"[A\-Z]-# {1\,2},");
        assert_eq!(differs(r"^\u0041{1,}$"), None);
        assert!(differs(r"^\q$").is_some());
    }
}
