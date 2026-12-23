//! Rules for a schema that cannot be what its author meant.

use honig::__private::{RegexError, plain_regex, unicode_regex};
use serde_json::Value;

use crate::json::{Fields, Keyword, Pointer};

/// Returns (pointer, message) for each schema of `root` that cannot be what its author meant: bounds that no value
/// meets, an `enum` or `const` value that its `type` refuses.
pub(crate) fn errors(root: &Value) -> Vec<(Pointer, String)> {
    let mut out = super::unsatisfiable::found(root);
    out.extend(super::enum_type::found(root));
    out
}

/// Why Unicode mode refuses a pattern.
pub(crate) enum PatternFault {
    /// No mode compiles it.
    Invalid,
    /// It escapes punctuation that needs no escape, such as `\_`. It means the same without the `\`.
    NeedlessEscape,
    /// It means something else without Unicode mode, the only mode that compiles it.
    OtherMeaning,
}

/// Returns each pattern of `root` that Unicode mode refuses, with its pointer, its message and why.
pub(crate) fn pattern_faults(root: &Value) -> Vec<(Pointer, (String, PatternFault))> {
    crate::walk::findings(root, patterns)
}

/// Returns why Unicode mode, which JSON Schema asks for, refuses `pattern`. `None` when it compiles.
fn pattern_error(pattern: &str) -> Option<(String, PatternFault)> {
    let unicode = unicode_regex(pattern).err()?;
    match plain_regex(pattern) {
        Err(e @ RegexError::TooLarge(_)) => {
            return Some((format!("is too large for Honig's regular expression engine: {e}"), PatternFault::Invalid));
        }
        Err(e) => return Some((format!("is not an ECMA-262 regular expression ({e})"), PatternFault::Invalid)),
        Ok(_) => {}
    }
    let plain = without_needless_escapes(pattern);
    if unicode_regex(&plain).is_ok() {
        return Some((
            format!("escapes punctuation that needs no escape, which Unicode mode refuses. Write it as `{plain}`"),
            PatternFault::NeedlessEscape,
        ));
    }
    let differs = differs(pattern).unwrap_or_else(|| format!("Unicode mode refuses it ({unicode})"));
    Some((
        format!("reads another way without Unicode mode, the only mode that compiles it: {differs}"),
        PatternFault::OtherMeaning,
    ))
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
/// pattern it cannot check would accept every value.
fn patterns(s: &crate::walk::Obj, ptr: &Pointer, out: &mut Vec<(Pointer, (String, PatternFault))>) {
    let own = s
        .keyword(Keyword::Pattern)
        .and_then(Value::as_str)
        .map(|p| (crate::json::join(ptr, Keyword::Pattern.as_str()), p));
    let keys =
        s.keyword(Keyword::PatternProperties).and_then(Value::as_object).into_iter().flat_map(serde_json::Map::keys);
    let keys =
        keys.map(|p| (crate::json::join(&crate::json::join(ptr, Keyword::PatternProperties.as_str()), p), p.as_str()));
    for (at, p) in own.into_iter().chain(keys) {
        if let Some((e, fault)) = pattern_error(p) {
            out.push((at, (format!("pattern `{p}` {e}"), fault)));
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
