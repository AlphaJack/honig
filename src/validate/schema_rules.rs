//! Rules for a schema that cannot be what its author meant.

use serde_json::Value;

use crate::json::{Fields, Keyword, Pointer};

/// Returns (pointer, message) for each schema of `root` that cannot be what its author meant: bounds that no value
/// meets, an `enum` or `const` value that its `type` refuses, a `pattern` that does not compile.
pub(crate) fn errors(root: &Value) -> Vec<(Pointer, String)> {
    let mut out = super::unsatisfiable::found(root);
    out.extend(super::enum_type::found(root));
    out.extend(crate::walk::findings(root, |s, ptr, out| patterns(s, ptr, out, false)));
    out
}

/// Returns (pointer, message) for each pattern of `root` that compiles only without Unicode mode and reads another way
/// there. Such a pattern is right in a description written for OAS 2.0 or 3.0, which ask for ECMA-262 5.1, a dialect
/// without Unicode mode; in a later one it is an error.
pub(crate) fn unicode_only(root: &Value) -> Vec<(Pointer, String)> {
    crate::walk::findings(root, |s, ptr, out| patterns(s, ptr, out, true))
}

/// Returns why `pattern` cannot be checked as its author meant, and whether it compiles without Unicode mode. Generated
/// code compiles it as ECMA-262 with the `u` flag, as JSON Schema asks, or else without it. That
/// fallback is right when both readings agree: when all that Unicode mode refuses is an escape of punctuation that
/// needs none, such as `\_` or `\:`. `None` when the pattern is fine.
fn pattern_error(pattern: &str) -> Option<(String, bool)> {
    let unicode = corvus_regex_ecma262::Regex::new(pattern, "u").err()?;
    match corvus_regex_ecma262::Regex::new(pattern, "") {
        Err(e @ corvus_regex_ecma262::Error::TooLarge(_)) => {
            return Some((format!("is too large for Honig's regular expression engine: {e}"), false));
        }
        Err(e) => return Some((format!("is not an ECMA-262 regular expression ({e})"), false)),
        Ok(_) => {}
    }
    if corvus_regex_ecma262::Regex::new(&without_needless_escapes(pattern), "u").is_ok() {
        return None;
    }
    let differs = differs(pattern).unwrap_or_else(|| format!("Unicode mode refuses it ({unicode})"));
    Some((format!("reads another way without Unicode mode, the only mode that compiles it: {differs}"), true))
}

/// The longest escape of ECMA-262.
const LONGEST_ESCAPE: &str = r"\u{10FFFF}";

/// The characters that Unicode mode lets a `\` escape.
const SYNTAX: &str = r"^$\.*+?()[]{}|/";

/// Returns `pattern` with the `\` dropped before punctuation that it escapes for no reason. Inside a class `\-` stays:
/// there it keeps `-` from forming a range.
fn without_needless_escapes(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    let mut class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(next) = chars.next() else { break };
                let needless = next.is_ascii_punctuation() && !SYNTAX.contains(next) && !(class && next == '-');
                if !needless {
                    out.push(c);
                }
                out.push(next);
                continue;
            }
            '[' => class = true,
            ']' => class = false,
            _ => {}
        }
        out.push(c);
    }
    out
}

/// Returns the first part of `pattern` that Unicode mode refuses and that means another thing without it: an escape
/// of a letter that is no ECMA-262 escape, a property that ECMA-262 lacks, or a brace that starts no quantifier.
fn differs(pattern: &str) -> Option<String> {
    let compiles = |part: &str| corvus_regex_ecma262::Regex::new(part, "u").is_ok();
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
                if !(crate::text::is_digits(min) && (max.is_empty() || crate::text::is_digits(max))) {
                    return Some(format!("`{part}` is no quantifier, and without it `{part}` is literal text"));
                }
            }
            _ => {}
        }
    }
    None
}

/// Pushes each `pattern` and `patternProperties` key of `s` that does not compile in Unicode mode: a type that claims a
/// pattern it cannot check would accept every value. With `unicode_only`, only those that compile without it; else
/// the others.
fn patterns(s: &crate::walk::Obj, ptr: &Pointer, out: &mut Vec<(Pointer, String)>, unicode_only: bool) {
    let own = s
        .keyword(Keyword::Pattern)
        .and_then(Value::as_str)
        .map(|p| (crate::json::join(ptr, Keyword::Pattern.as_str()), p));
    let keys =
        s.keyword(Keyword::PatternProperties).and_then(Value::as_object).into_iter().flat_map(serde_json::Map::keys);
    let keys =
        keys.map(|p| (crate::json::join(&crate::json::join(ptr, Keyword::PatternProperties.as_str()), p), p.as_str()));
    for (at, p) in own.into_iter().chain(keys) {
        if let Some((e, compiles)) = pattern_error(p)
            && compiles == unicode_only
        {
            out.push((at, format!("pattern `{p}` {e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `\-` stays inside a class only. An escape that ECMA-262 has and a quantifier without a maximum mean the same in
    /// Unicode mode.
    #[test]
    fn a_class_ends_at_its_bracket_and_valid_escapes_and_open_quantifiers_are_kept() {
        assert_eq!(without_needless_escapes(r"[A\-Z]\-\#"), r"[A\-Z]-#");
        assert_eq!(differs(r"^\u0041{1,}$"), None);
        assert!(differs(r"^\q$").is_some());
    }
}
