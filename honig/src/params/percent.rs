//! Percent-encoding and decoding of parameter text.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

/// Every byte but RFC 3986's unreserved ones (`A-Z a-z 0-9 - . _ ~`).
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

/// [`COMPONENT`] without the reserved characters of RFC 3986 for `allowReserved`.
const RESERVED_KEPT: &AsciiSet = &COMPONENT
    .remove(b':')
    .remove(b'/')
    .remove(b'?')
    .remove(b'#')
    .remove(b'[')
    .remove(b']')
    .remove(b'@')
    .remove(b'!')
    .remove(b'$')
    .remove(b'&')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*')
    .remove(b'+')
    .remove(b',')
    .remove(b';')
    .remove(b'=');

/// The characters that RFC 3986 allows in a query: [`RESERVED_KEPT`] without `#`, `[` and `]`.
const QUERY_KEPT: &AsciiSet = &RESERVED_KEPT.add(b'#').add(b'[').add(b']');

/// Returns `s` as a query string: what a URI query cannot hold is percent-encoded, and an escape `%XX` stays.
pub(crate) fn query_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('%') {
        out.extend(utf8_percent_encode(before, QUERY_KEPT));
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
    out.extend(utf8_percent_encode(rest, QUERY_KEPT));
    out
}

/// [`RESERVED_KEPT`] that still encodes `/`, `?` and `#`. A path value that contains
/// one would end its segment, its path or the URL (3.2 Path Templating: "MUST
/// NOT contain any unescaped generic syntax characters").
const PATH_RESERVED_KEPT: &AsciiSet = &RESERVED_KEPT.add(b'/').add(b'?').add(b'#');

/// Returns `s` percent-encoded. With `allow_reserved` the RFC 3986 reserved characters pass through.
pub fn percent_encode(s: &str, allow_reserved: bool) -> String {
    utf8_percent_encode(s, if allow_reserved { RESERVED_KEPT } else { COMPONENT }).to_string()
}

/// Returns [`percent_encode`] for a path parameter. `allow_reserved` keeps every reserved character except `/`, `?` and `#`.
pub(crate) fn pct_path(s: &str, allow_reserved: bool) -> String {
    utf8_percent_encode(s, if allow_reserved { PATH_RESERVED_KEPT } else { COMPONENT }).to_string()
}

/// Writes [`percent_encode`] of `s` into `out`.
pub(crate) fn push_pct(out: &mut String, s: &str, allow_reserved: bool) {
    out.extend(utf8_percent_encode(s, if allow_reserved { RESERVED_KEPT } else { COMPONENT }));
}

/// Writes [`pct_path`] of `s` into `out`.
pub(crate) fn push_pct_path(out: &mut String, s: &str, allow_reserved: bool) {
    out.extend(utf8_percent_encode(s, if allow_reserved { PATH_RESERVED_KEPT } else { COMPONENT }));
}

/// Decodes `%XX` escapes. Invalid escapes stay as they are. `None` when the decoded bytes are not UTF-8.
pub fn pct_decode(s: &str) -> Option<String> {
    percent_decode_str(s).decode_utf8().ok().map(std::borrow::Cow::into_owned)
}
