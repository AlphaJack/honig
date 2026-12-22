//! Percent-encoding and decoding of parameter text.

use percent_encoding::{percent_decode_str, percent_encode_byte};

use crate::uri::{ByteSet, PLAIN, QUERY, ascii};

/// RFC 3986's unreserved bytes (`A-Z a-z 0-9 - . _ ~`).
static UNRESERVED: ByteSet = ascii("-._~", "");

/// [`UNRESERVED`] and the reserved characters of RFC 3986 for `allowReserved`.
static RESERVED: ByteSet = ascii(PLAIN, ":/?#[]@");

/// [`RESERVED`] without `/`, `?` and `#`. A path value that contains one would end its segment, its path or the URL
/// (3.2 Path Templating: "MUST NOT contain any unescaped generic syntax characters").
static PATH_RESERVED: ByteSet = ascii(PLAIN, ":[]@");

/// Appends `s` to `out` with each byte outside `kept` percent-encoded.
fn push_encoded(out: &mut String, s: &str, kept: &ByteSet) {
    out.reserve(s.len());
    let mut from = 0;
    for (i, b) in s.bytes().enumerate() {
        if !kept[usize::from(b)] {
            out.push_str(s.get(from..i).unwrap_or_default());
            out.push_str(percent_encode_byte(b));
            from = i + 1;
        }
    }
    out.push_str(s.get(from..).unwrap_or_default());
}

/// Returns `s` as a query string: what a URI query cannot hold is percent-encoded, and an escape `%XX` stays.
pub(crate) fn query_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('%') {
        push_encoded(&mut out, before, &QUERY);
        out.push('%');
        match after.get(..2).filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit())) {
            Some(hex) => {
                out.push_str(hex);
                rest = after.get(2..).unwrap_or_default();
            }
            None => {
                out.push_str("25");
                rest = after;
            }
        }
    }
    push_encoded(&mut out, rest, &QUERY);
    out
}

/// Returns `s` percent-encoded. With `allow_reserved` the RFC 3986 reserved characters pass through.
pub fn percent_encode(s: &str, allow_reserved: bool) -> String {
    let mut out = String::new();
    push_pct(&mut out, s, allow_reserved);
    out
}

/// Returns [`percent_encode`] for a path parameter. `allow_reserved` keeps every reserved character except `/`, `?` and `#`.
pub(crate) fn pct_path(s: &str, allow_reserved: bool) -> String {
    let mut out = String::new();
    push_pct_path(&mut out, s, allow_reserved);
    out
}

/// Writes [`percent_encode`] of `s` into `out`.
pub(crate) fn push_pct(out: &mut String, s: &str, allow_reserved: bool) {
    push_encoded(out, s, if allow_reserved { &RESERVED } else { &UNRESERVED });
}

/// Writes [`pct_path`] of `s` into `out`.
pub(crate) fn push_pct_path(out: &mut String, s: &str, allow_reserved: bool) {
    push_encoded(out, s, if allow_reserved { &PATH_RESERVED } else { &UNRESERVED });
}

/// Decodes `%XX` escapes. Invalid escapes stay as they are. `None` when the decoded bytes are not UTF-8.
pub fn pct_decode(s: &str) -> Option<String> {
    percent_decode_str(s).decode_utf8().ok().map(std::borrow::Cow::into_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_stays_or_each_of_its_bytes_is_escaped() {
        type Encode = fn(&str) -> String;
        let encoders: [(Encode, &str); 4] = [
            (|s| percent_encode(s, false), "-._~"),
            (|s| percent_encode(s, true), "-._~:/?#[]@!$&'()*+,;="),
            (|s| pct_path(s, true), "-._~:[]@!$&'()*+,;="),
            (query_string, "-._~:/?@!$&'()*+,;="),
        ];
        for (encode, kept) in encoders {
            for c in ('\0'..='\u{ff}').chain(['\u{20ac}', '\u{1f41d}']) {
                let text = c.to_string();
                let escaped = text.bytes().map(|b| format!("%{b:02X}")).collect::<Vec<_>>().concat();
                let one = if c.is_ascii_alphanumeric() || kept.contains(c) { &text } else { &escaped };
                assert_eq!(encode(&format!("a{c}{c}b")), format!("a{one}{one}b"), "{kept}: {c:?}");
            }
        }
    }
}
