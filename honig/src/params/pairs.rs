//! A request target, a query and a `Cookie` header split into their parts and pairs.

use std::borrow::Cow;

/// Splits `path?query` into its parts. An absolute target (`https://host/path?query`) loses its `scheme://host`:
/// it routes by its path.
#[inline]
pub fn split_target(target: &str) -> (&str, &str) {
    // Absolute-form targets (`https://host/path` from proxies or operation
    // servers) route by their path.
    let target = match target.split_once("://") {
        Some((scheme, rest)) if !scheme.contains('/') => rest.find('/').and_then(|i| rest.get(i..)).unwrap_or("/"),
        _ => target,
    };
    target.split_once('?').unwrap_or((target, ""))
}

/// Parses a query string into decoded (key, value) pairs, each with its value as sent.
pub fn parse_query(q: &str) -> Vec<Pair<'_>> {
    q.split('&')
        .filter_map(|piece| {
            let (name, value) = form_urlencoded::parse(piece.as_bytes()).next()?;
            Some((name, value, piece.split_once('=').map_or("", |(_, sent)| sent)))
        })
        .collect()
}

/// Parses a query string into decoded (key, value) pairs, like [`parse_query`], but fails where it would replace text
/// that is not UTF-8.
///
/// # Errors
/// A name or value is not UTF-8 once percent-decoded.
pub fn parse_query_strict(q: &str) -> Result<Vec<Pair<'_>>, crate::Rejection> {
    q.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let name = form_text(name)?;
            Ok((name, form_text(value)?, value))
        })
        .collect()
}

/// Decodes one name or value of a query string: `+` is a space, then percent signs.
pub(crate) fn form_text(s: &str) -> Result<Cow<'_, str>, crate::Rejection> {
    if !s.contains(['+', '%']) {
        return Ok(Cow::Borrowed(s));
    }
    let decoded = if s.contains('+') {
        percent_encoding::percent_decode_str(&s.replace('+', " ")).decode_utf8().map(|t| Cow::Owned(t.into_owned()))
    } else {
        percent_encoding::percent_decode_str(s).decode_utf8()
    };
    decoded.map_err(|_utf8| crate::Rejection::invalid("/query", "is not UTF-8 once decoded"))
}

/// A decoded name and value of a query string, and the value as sent.
///
/// They are borrowed from the target unless decoding changed them. A list in one value splits the sent text, so an
/// escaped comma (`%2C`) stays in its item.
pub type Pair<'a> = (Cow<'a, str>, Cow<'a, str>, &'a str);

/// Decoded query pairs.
pub type Query<'a> = [Pair<'a>];

/// Returns the trimmed (name, value) pairs of a `Cookie` header (RFC 6265 section 4.2.1). A piece without `=` or
/// without a name is skipped. Quotes stay in the value.
pub(crate) fn cookie_pairs(header: &str) -> impl Iterator<Item = (&str, &str)> {
    header.split(';').filter_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        let name = name.trim();
        (!name.is_empty()).then(|| (name, value.trim()))
    })
}

/// Parses a `Cookie` header into (name, value) pairs.
pub fn parse_cookies(header: &str) -> Vec<(String, String)> {
    cookie_pairs(header).map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

#[cfg(test)]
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

    proptest::proptest! {
        /// The strict parse gives the pairs of `form_urlencoded` and fails where that would replace bytes that are not
        /// UTF-8.
        #[test]
        fn strict_query_matches_form_urlencoded(q in "(a|=|&|\\+|%|%20|%C3|%A9|%FF|é)*") {
            let lossy = parse_query(&q);
            let replaced = lossy.iter().flat_map(|(k, v, _)| [k, v]).any(|t| t.contains(char::REPLACEMENT_CHARACTER));
            match parse_query_strict(&q) {
                Ok(pairs) => proptest::prop_assert_eq!(pairs, lossy),
                Err(_) => proptest::prop_assert!(replaced),
            }
        }
    }
}
