//! The characters that a path template may contain.

/// Returns the error for a path template with a character that RFC 3986 does not allow in a URL path: outside
/// `pchar`, `/` and `{name}` templates, or a `%` not followed by two hex digits.
pub(super) fn path_character(path: &str) -> Option<String> {
    let mut rest = path;
    while let Some(c) = rest.chars().next() {
        let after = rest.get(c.len_utf8()..).unwrap_or("");
        rest = match c {
            '{' if after.contains('}') => after.split_once('}').map_or("", |(_, tail)| tail),
            '%' if after.get(..2).is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit())) => after,
            _ if c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:@/".contains(c) => after,
            _ => return Some(format!("a URL path cannot contain {c:?}. Percent-encode it or remove it")),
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
