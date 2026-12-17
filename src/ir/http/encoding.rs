//! The `encoding` of a media type: the content type of each part.

use serde_json::Value;

use crate::json;
use crate::json::{Fields, Member};

/// Multipart parts nested inside multipart parts that get their own encoding.
const MAX_ENCODING_DEPTH: usize = 3;

/// Returns `encoding.<property>.contentType` of a form or multipart media type. Inside a
/// `multipart/*` part also its own `encoding` (`meta/inner`),
/// `prefixEncoding` (`files/0`) and `itemEncoding` (`files/*`).
pub(super) fn property_encoding(media_obj: &Value) -> Vec<(String, String)> {
    let mut out = vec![];
    for (prop, enc) in media_obj.keyword(Member::Encoding).and_then(Value::as_object).into_iter().flatten() {
        nested_encoding(prop, enc, &mut out, 0);
    }
    out
}

fn nested_encoding(path: &str, enc: &Value, out: &mut Vec<(String, String)>, depth: usize) {
    let ct = enc.keyword(Member::ContentType).and_then(Value::as_str);
    if let Some(ct) = ct {
        out.push((path.to_owned(), ct.to_owned()));
    }
    // Nested encodings apply to a part that is itself multipart.
    if depth >= MAX_ENCODING_DEPTH
        || !ct.is_some_and(|ct| ct.trim_start().to_ascii_lowercase().starts_with("multipart/"))
    {
        return;
    }
    for (k, e) in enc.keyword(Member::Encoding).and_then(Value::as_object).into_iter().flatten() {
        nested_encoding(&format!("{path}/{k}"), e, out, depth + 1);
    }
    for (i, e) in json::items(enc.keyword(Member::PrefixEncoding)) {
        nested_encoding(&format!("{path}/{i}"), e, out, depth + 1);
    }
    if let Some(e) = enc.keyword(Member::ItemEncoding) {
        nested_encoding(&format!("{path}/*"), e, out, depth + 1);
    }
}

/// Returns `prefixEncoding` / `itemEncoding` content types keyed by position or `*`.
pub(super) fn positional_encoding(media_obj: &Value, open_prefix: Option<usize>) -> Vec<(String, String)> {
    let ct = |e: &Value| e.keyword(Member::ContentType).and_then(Value::as_str).map(String::from);
    let mut out: Vec<(String, String)> = media_obj
        .keyword(Member::PrefixEncoding)
        .and_then(Value::as_array)
        .map(|es| es.iter().enumerate().filter_map(|(i, e)| Some((i.to_string(), ct(e)?))).collect())
        .unwrap_or_default();
    if let Some(c) = media_obj.keyword(Member::ItemEncoding).and_then(ct) {
        out.push(("*".to_owned(), c));
    }
    if let Some(n) = open_prefix {
        out.push(("prefix".to_owned(), n.to_string()));
    }
    out
}
