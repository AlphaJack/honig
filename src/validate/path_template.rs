//! The characters that a path template may contain.

use honig::__private::{is_hex, is_path_char, percent_encode};

/// Returns the error for a path template with a character that RFC 3986 does not allow in a URL path: outside
/// `pchar`, `/` and `{name}` templates, or a `%` not followed by two hex digits.
pub(super) fn path_character(path: &str) -> Option<String> {
    let (_, c) = invalid(path)?;
    Some(format!("a URL path cannot contain {c:?}. Percent-encode it or remove it"))
}

/// Returns `path` with each character that [`path_character`] refuses percent-encoded as UTF-8.
pub(crate) fn percent_encoded(path: &str) -> String {
    let (mut out, mut rest) = (String::new(), path);
    while let Some((at, c)) = invalid(rest) {
        let (valid, from) = rest.split_at(at);
        out.push_str(valid);
        out.push_str(&percent_encode(&c.to_string(), false));
        rest = from.get(c.len_utf8()..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

/// Returns the byte offset and the first character of `path` that a URL path cannot contain.
fn invalid(path: &str) -> Option<(usize, char)> {
    let mut rest = path;
    while let Some(c) = rest.chars().next() {
        let after = rest.get(c.len_utf8()..).unwrap_or("");
        rest = match c {
            '{' if after.contains('}') => after.split_once('}').map_or("", |(_, tail)| tail),
            '%' if after.get(..2).is_some_and(is_hex) => after,
            _ if is_path_char(c) => after,
            _ => return Some((path.len() - rest.len(), c)),
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `{` without its `}` is no template.
    #[test]
    fn an_open_brace_alone_is_an_error() {
        assert_eq!(path_character("/orders/{id}"), None);
        assert!(path_character("/orders/{id").is_some());
    }
}
