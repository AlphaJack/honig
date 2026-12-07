//! A request target, a query and a `Cookie` header split into their parts and pairs.

use std::borrow::Cow;

/// Splits `path?query` into its parts. An absolute target (`https://host/path?query`) loses its `scheme://host`:
/// it routes by its path.
pub fn split_target(target: &str) -> (&str, &str) {
    // Absolute-form targets (`https://host/path` from proxies or operation
    // servers) route by their path.
    let target = match target.split_once("://") {
        Some((scheme, rest)) if !scheme.contains('/') => rest.find('/').and_then(|i| rest.get(i..)).unwrap_or("/"),
        _ => target,
    };
    target.split_once('?').unwrap_or((target, ""))
}

/// Parses a query string into decoded (key, value) pairs.
pub fn parse_query(q: &str) -> Vec<(Cow<'_, str>, Cow<'_, str>)> {
    form_urlencoded::parse(q.as_bytes()).collect()
}

/// Fails when a name or value of the query string `q` does not decode to UTF-8: [`parse_query`] would replace it.
///
/// # Errors
/// A name or value is not UTF-8 once percent-decoded.
pub fn check_query(q: &str) -> Result<(), crate::Reason> {
    let text = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8().is_ok();
    if q.split(['&', '=']).all(text) {
        Ok(())
    } else {
        Err(crate::Reason::invalid("/query", "is not UTF-8 once decoded"))
    }
}

/// Decoded query pairs. They are borrowed from the target unless decoding changed them.
pub type Query<'a> = [(Cow<'a, str>, Cow<'a, str>)];

/// Returns the trimmed (name, value) pairs of a `Cookie` header (RFC 6265 section 4.2.1). A piece without `=` or
/// without a name is skipped. Quotes stay in the value.
#[cfg(feature = "cookie")]
pub(crate) fn cookie_pairs(header: &str) -> impl Iterator<Item = (&str, &str)> {
    header.split(';').filter_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        let name = name.trim();
        (!name.is_empty()).then(|| (name, value.trim()))
    })
}

/// Parses a `Cookie` header into (name, value) pairs.
#[cfg(feature = "cookie")]
pub fn parse_cookies(header: &str) -> Vec<(String, String)> {
    cookie_pairs(header).map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

#[cfg(all(test, feature = "cookie"))]
mod tests {
    use super::*;

    /// The cases of `cookie::Cookie::split_parse`, which this replaces.
    #[test]
    fn cookie_pairs_are_trimmed_and_need_a_name() {
        let cases: [(&str, &[(&str, &str)]); 20] = [
            ("", &[]),
            (";;", &[]),
            ("name=value", &[("name", "value")]),
            ("a=%20", &[("a", "%20")]),
            ("a=d#$%^&*()_", &[("a", "d#$%^&*()_")]),
            ("  name=value  ", &[("name", "value")]),
            ("name=value;;other=key", &[("name", "value"), ("other", "key")]),
            ("name=value ;  ; other=key;; ", &[("name", "value"), ("other", "key")]),
            (";a=1 ;  ; b= ", &[("a", "1"), ("b", "")]),
            (";a=1 ;  ; =v ; c=", &[("a", "1"), ("c", "")]),
            (" ;   a=1 ;  ; =v ; ;;c===  ", &[("a", "1"), ("c", "==")]),
            ("flag; a=1", &[("a", "1")]),
            ("a=\"quoted value\"", &[("a", "\"quoted value\"")]),
            ("name=value  ", &[("name", "value")]),
            ("name=value;  ;other=key", &[("name", "value"), ("other", "key")]),
            ("name=value ;  ;other=key", &[("name", "value"), ("other", "key")]),
            ("name=value ;  ; other=key", &[("name", "value"), ("other", "key")]),
            ("name=value ;  ; other=key ", &[("name", "value"), ("other", "key")]),
            (";name=value ;  ; other=key ", &[("name", "value"), ("other", "key")]),
            (";a=1 ;  ; b=2 ", &[("a", "1"), ("b", "2")]),
        ];
        for (header, pairs) in cases {
            assert_eq!(cookie_pairs(header).collect::<Vec<_>>(), pairs, "{header:?}");
        }
    }
}
