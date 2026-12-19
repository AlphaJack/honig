//! `multipart/form-data` bodies.

use std::borrow::Cow;
use std::fmt::Write as _;

use bytes::Bytes;
use serde::Serialize;
use serde::de::{self, DeserializeOwned};
use serde_json::Value;

use super::part_value::PartValue;
use super::parts::{Part, boundary_of, parts};
use crate::ClientError;
use crate::base64::base64;
use crate::binary::{raw_mark, raw_part, raw_parts};
use crate::error::to_value;
#[cfg(feature = "xml")]
use crate::media::is_xml_media;
use crate::media::media_essence;
use crate::params::{key_order, ordered};
use crate::text::{DecodeError, DecodeSide, push_all};

const BOUNDARY: &str = concat!(env!("CARGO_PKG_NAME"), "-boundary-7MA4YWxkTrZu0gW");

/// Multipart bodies nested deeper than this are kept as one part's bytes.
const MAX_NESTING: usize = 4;

/// The media type that each multipart part goes out as when the description lists several (`encoding: {icon:
/// {contentType: "image/png, image/jpeg"}}`).
///
/// A part not named here goes out as the first listed type.
///
/// 3.2 Encoding Object: "implementations MUST provide a mechanism for applications to
/// indicate which media type is intended".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartTypes(Vec<(String, String)>);

impl<K: Into<String>, V: Into<String>, const N: usize> From<[(K, V); N]> for PartTypes {
    fn from(pairs: [(K, V); N]) -> Self {
        Self(pairs.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }
}

impl PartTypes {
    /// Creates a choice that sends every part as its first listed type.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Sends part `part` as `media`.
    #[must_use]
    pub fn with(mut self, part: impl Into<String>, media: impl Into<String>) -> Self {
        self.0.push((part.into(), media.into()));
        self
    }

    /// Returns one media type per part. That is the chosen one or else the first of the comma-separated list in
    /// `declared`. Errors: a chosen type that the part does not list or a part that the body does not declare. Ranges
    /// such as `image/*` allow any of their types.
    #[doc(hidden)]
    pub fn choose<'a>(&'a self, declared: &[(&'a str, &'a str)]) -> Result<Vec<(&'a str, &'a str)>, ClientError> {
        if let Some((part, _)) = self.0.iter().find(|(p, _)| !declared.iter().any(|(d, _)| d == p)) {
            return Err(ClientError::Encode(format!("part `{part}` has no `encoding` with a list of media types")));
        }
        declared
            .iter()
            .map(|&(part, list)| {
                let mut listed = list.split(',').map(str::trim).filter(|m| !m.is_empty());
                let first = listed.clone().next().unwrap_or(list);
                match self.0.iter().rev().find(|(p, _)| p == part) {
                    None => Ok((part, first)),
                    Some((_, m)) if listed.any(|d| crate::media::media_matches(m, d)) => Ok((part, m.as_str())),
                    Some((_, m)) => {
                        Err(ClientError::Encode(format!("part `{part}` cannot be `{m}`: it lists `{list}`")))
                    }
                }
            })
            .collect()
    }
}

/// Returns `multipart/form-data`: one part per property (arrays: one per item).
/// Strings are sent as text. Everything else is sent as JSON. Returns (content type, body).
pub fn multipart_encode<T: Serialize>(v: &T, types: &[(&str, &str)]) -> Result<(String, Vec<u8>), ClientError> {
    multipart_encode_with(v, types, &[])
}

/// Returns [`multipart_encode`] with extra (property, header, value) part headers.
/// Errors: the value does not encode.
pub fn multipart_encode_with<T: Serialize>(
    v: &T,
    types: &[(&str, &str)],
    headers: &[(&str, &str, String)],
) -> Result<(String, Vec<u8>), ClientError> {
    raw_parts(|| multipart_encode_in(v, types, headers))
}

/// Returns [`multipart_encode_with`] inside its conversion.
fn multipart_encode_in<T: Serialize>(
    v: &T,
    types: &[(&str, &str)],
    headers: &[(&str, &str, String)],
) -> Result<(String, Vec<u8>), ClientError> {
    let value = to_value(v)?;
    let mut parts = Vec::new();
    if let Value::Object(o) = &value {
        let order = raw_parts(|| key_order(v));
        for (k, x) in ordered(o, &order) {
            let mut extra = String::new();
            for (_, h, v) in headers.iter().filter(|(p, ..)| p == k) {
                push_all(&mut extra, &[h, ": ", &v.replace(['\r', '\n'], " "), "\r\n"]);
            }
            match x {
                Value::Null => {}
                Value::Array(a) if !declared(types, k).is_some_and(is_multipart) => {
                    for e in a {
                        parts.push(named_part(0, k, k, e, types, &extra)?);
                    }
                }
                other @ (Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Object(_)) => {
                    parts.push(named_part(0, k, k, other, types, &extra)?);
                }
            }
        }
    }
    Ok(assemble("multipart/form-data", &parts))
}

/// Returns the content type and the body of a `media` multipart body of `parts`, each its header lines and its bytes.
/// The boundary is [`BOUNDARY`], a dash and a counter that no part contains. Each place where a part contains the
/// boundary and its dash rules out one counter of the same width, so one of `places + 1` counters is free: one pass.
pub(super) fn assemble(media: &str, parts: &[(String, Vec<u8>)]) -> (String, Vec<u8>) {
    let mut boundary = [BOUNDARY, "-"].concat();
    let finder = memchr::memmem::Finder::new(boundary.as_bytes());
    let after: Vec<&[u8]> = parts
        .iter()
        .flat_map(|(head, data)| [head.as_bytes(), data.as_slice()])
        .flat_map(|bytes| finder.find_iter(bytes).map(|at| bytes.get(at + finder.needle().len()..).unwrap_or_default()))
        .collect();
    let width = after.len().to_string().len();
    let taken: std::collections::BTreeSet<&[u8]> = after.iter().filter_map(|a| a.get(..width)).collect();
    let stem = boundary.len();
    for n in 0..=after.len() {
        boundary.truncate(stem);
        write!(boundary, "{n:0width$}").ok();
        if !boundary.as_bytes().get(stem..).is_some_and(|c| taken.contains(c)) {
            break;
        }
    }
    let delimiter = |body: &mut Vec<u8>| {
        body.extend_from_slice(b"--");
        body.extend_from_slice(boundary.as_bytes());
    };
    // `--`, the boundary and three line ends per part, then `--`, the boundary and `--` with a line end.
    let framing = boundary.len() + "--\r\n\r\n\r\n".len();
    let size = parts.iter().map(|(head, data)| framing + head.len() + data.len()).sum::<usize>();
    let mut body = Vec::with_capacity(size + boundary.len() + "----\r\n".len());
    for (head, data) in parts {
        delimiter(&mut body);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(head.as_bytes());
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    delimiter(&mut body);
    body.extend_from_slice(b"--\r\n");
    (format!("{media}; boundary={boundary}"), body)
}

/// Returns the content type that `encoding` declares for a part path (`meta`, `meta/inner`
/// or `files/0`). The fallback is the `*` entry of the path (`files/*`).
fn declared<'t>(types: &[(&'t str, &'t str)], path: &str) -> Option<&'t str> {
    let find = |p: &str| types.iter().find(|(k, _)| *k == p).map(|(_, ct)| *ct);
    find(path).or_else(|| path.rsplit_once('/').and_then(|(parent, _)| find(&format!("{parent}/*"))))
}

fn is_multipart(ct: &str) -> bool {
    starts_with_ignore_case(ct.trim_start(), "multipart/")
}

/// Does `text` start with `prefix`, ignoring ASCII case?
fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.as_bytes().get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// Returns the header lines and the bytes of one `form-data` part named `name` (encodings at `path`) `depth` bodies
/// deep.
fn named_part(
    depth: usize,
    path: &str,
    name: &str,
    x: &Value,
    types: &[(&str, &str)],
    extra: &str,
) -> Result<(String, Vec<u8>), ClientError> {
    let (ct, data, file) = part_value(path, x, types, depth)?;
    // `Content-Transfer-Encoding: base64` among the part's headers (a `contentEncoding: base64` field): the body as
    // base64.
    let base64_part = extra.lines().any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("content-transfer-encoding") && v.trim().eq_ignore_ascii_case("base64")
        })
    });
    let data = if base64_part { base64(&data).into_bytes() } else { data };
    let disposition = match file {
        // A file without a name of its own is named after its field.
        PartKind::File(filename) => {
            format!("name=\"{}\"; filename=\"{}\"", quote(name), quote(filename.as_deref().unwrap_or(name)))
        }
        PartKind::Field => format!("name=\"{}\"", quote(name)),
    };
    Ok((
        format!("Content-Disposition: form-data; {disposition}\r\nContent-Type: {}\r\n{extra}", media_type(&ct)?),
        data,
    ))
}

/// Returns `ct` for the `Content-Type` line of a part. Errors: it has a control character, which would end the line.
pub(super) fn media_type(ct: &str) -> Result<&str, ClientError> {
    if ct.chars().any(char::is_control) {
        return Err(ClientError::Encode(format!(
            "a part's media type `{}` has a control character",
            ct.escape_debug()
        )));
    }
    Ok(ct)
}

/// Returns `name` for a `Content-Disposition` parameter, escaped as an HTML form escapes it: a quote would end the
/// parameter and a line break would start a header of its own.
fn quote(name: &str) -> Cow<'_, str> {
    if name.contains(['"', '\r', '\n']) {
        name.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A").into()
    } else {
        name.into()
    }
}

/// What a part carries. That is the value of a field or a file with its own name if it has one.
enum PartKind {
    Field,
    File(Option<String>),
}

/// Returns the content type, bytes and [`PartKind`] of a part. A part declared
/// `multipart/*` that contains an object or a list nests its own parts. They are
/// named (`encoding`) or positional (`prefixEncoding` and `itemEncoding`).
fn part_value(
    path: &str,
    x: &Value,
    types: &[(&str, &str)],
    depth: usize,
) -> Result<(String, Vec<u8>, PartKind), ClientError> {
    let declared = declared(types, path);
    if let Some(d) = declared.filter(|d| is_multipart(d) && depth < MAX_NESTING)
        && matches!(x, Value::Object(_) | Value::Array(_))
    {
        let parts: Vec<(String, Vec<u8>)> = match x {
            Value::Object(o) => o
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| named_part(depth + 1, &format!("{path}/{k}"), k, v, types, ""))
                .collect::<Result<_, _>>()?,
            Value::Array(a) => a
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let (ct, data, _) = part_value(&format!("{path}/{i}"), v, types, depth + 1)?;
                    Ok((format!("Content-Type: {}\r\n", media_type(&ct)?), data))
                })
                .collect::<Result<_, ClientError>>()?,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => vec![],
        };
        // The enclosing body picks a boundary that this one does not contain.
        let (ct, body) = assemble(media_essence(d), &parts);
        return Ok((ct, body, PartKind::Field));
    }
    // An object or a list declared XML is an XML document. Its root has the name of the part.
    #[cfg(feature = "xml")]
    if let Some(d) = declared.filter(|d| is_xml_media(d))
        && matches!(x, Value::Object(_) | Value::Array(_))
    {
        let root = path.rsplit('/').find(|s| !s.is_empty() && !s.bytes().all(|b| b.is_ascii_digit())).unwrap_or("item");
        return Ok((d.to_owned(), crate::codec::xml::tree::xml_document(root, x)?, PartKind::Field));
    }
    let (ct, data, file) = match x {
        Value::String(s) => match raw_part(s) {
            Some(raw) => {
                let ct = raw.media_type.unwrap_or_else(|| "application/octet-stream".to_owned());
                (ct, Vec::from(raw.bytes), PartKind::File(raw.filename))
            }
            None => ("text/plain".to_owned(), s.clone().into_bytes(), PartKind::Field),
        },
        // 3.2 Encoding Object defaults: `number`, `integer` and `boolean` are
        // `text/plain`. `object` and `array` are `application/json`.
        x @ (Value::Bool(_) | Value::Number(_)) => {
            ("text/plain".to_owned(), x.to_string().into_bytes(), PartKind::Field)
        }
        other @ (Value::Null | Value::Array(_) | Value::Object(_)) => {
            ("application/json".to_owned(), other.to_string().into_bytes(), PartKind::Field)
        }
    };
    // `encoding.<property>.contentType` wins over the default of the value's kind.
    Ok((declared.map_or(ct, str::to_owned), data, file))
}

/// Decodes a `multipart/form-data` body; file parts reach [`Binary`](crate::Binary) fields unchanged.
pub fn multipart_decode<T: DeserializeOwned, S: DecodeSide>(
    side: S,
    content_type: &str,
    body: impl Into<Bytes>,
) -> Result<T, S::Error> {
    let body = body.into();
    raw_parts(|| multipart_decode_in(content_type, &body)).map_err(|e| side.fail(e))
}

/// Returns [`multipart_decode`] inside its conversion.
fn multipart_decode_in<T: DeserializeOwned>(content_type: &str, body: &Bytes) -> Result<T, DecodeError> {
    let boundary =
        boundary_of(content_type).ok_or_else(|| DecodeError::malformed(body, "multipart body without boundary"))?;
    let parts = parts(body, boundary).map_err(|e| DecodeError::malformed(body, e))?;
    let value = parts_of(&parts, 0).map_err(|e| DecodeError::malformed(body, e))?;
    T::deserialize(value)
        .or_else(|_| parts_of(&parts, 0).map_or_else(|e| Err(de::Error::custom(e)), |v| T::deserialize(v.explained())))
        .map_err(|e| DecodeError::invalid(body, e))
}

/// Returns the parts of a multipart body: the named ones, or else a list. A JSON or XML part is lent, not copied.
fn parts_of<'p>(parts: &'p [Part<'_>], depth: usize) -> Result<PartValue<'p>, String> {
    let mut named = vec![];
    let mut list = vec![];
    for part in parts {
        let value = part_of(part, depth)?;
        match &part.name {
            Some(name) => PartValue::push(&mut named, Cow::Borrowed(name.as_ref()), value),
            None => list.push(value),
        }
    }
    Ok(if named.is_empty() && !list.is_empty() { PartValue::List(list) } else { PartValue::Named(named) })
}

/// Returns the value of one part by its media type.
fn part_of<'p>(part: &'p Part<'_>, depth: usize) -> Result<PartValue<'p>, String> {
    const JSON: &[u8] = b"json";
    let part_type = part.content_type.unwrap_or("");
    if let Some(b) = is_multipart(part_type).then(|| boundary_of(part_type)).flatten().filter(|_| depth < MAX_NESTING) {
        return parts_value(&part.data, b, depth + 1).map(PartValue::Value);
    }
    let json = part_type.as_bytes().windows(JSON.len()).any(|w| w.eq_ignore_ascii_case(JSON));
    let textual = part_type.is_empty() || starts_with_ignore_case(part_type, "text/") || json;
    // A file or a binary part is never text: no UTF-8 pass over its bytes.
    let text = (textual && part.filename.is_none()).then(|| crate::text::utf8(&part.data)).flatten();
    let mark = || raw_mark(&part.data, part.filename.as_deref(), Some(part_type).filter(|t| !t.is_empty()));
    Ok(match text {
        Some(_) if json => PartValue::Json { text: &part.data, whole: false, explain: false },
        Some(text) => PartValue::Text(text),
        #[cfg(feature = "xml")]
        None if is_xml_media(part_type) => PartValue::Xml { text: &part.data, mark: mark() },
        None => PartValue::Value(Value::String(mark())),
    })
}

/// Returns the parts of a nested multipart body as a value, as [`parts_of`] reads them.
fn parts_value(body: &Bytes, boundary: &str, depth: usize) -> Result<Value, String> {
    let parts = parts(body, boundary)?;
    parts_of(&parts, depth).map(PartValue::into_value)
}

/// Returns the `header` of the first `multipart/form-data` part named `name`.
pub fn part_header(content_type: &str, body: &[u8], name: &str, header: &str) -> Option<String> {
    parts(&Bytes::copy_from_slice(body), boundary_of(content_type)?)
        .ok()?
        .into_iter()
        .find(|p| p.name.as_deref() == Some(name))
        .and_then(|p| p.header(header).map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An object of parts declared `multipart/*` at each level nests `MAX_NESTING` bodies deep. The level below is
    /// its JSON.
    #[test]
    fn named_parts_nest_up_to_the_limit() {
        let order = serde_json::json!({"a": {"b": {"c": {"d": {"e": {"sku": "A1"}}}}}});
        let types = [
            ("a", "multipart/mixed"),
            ("a/b", "multipart/mixed"),
            ("a/b/c", "multipart/mixed"),
            ("a/b/c/d", "multipart/mixed"),
            ("a/b/c/d/e", "multipart/mixed"),
        ];
        let (_, body) = multipart_encode(&order, &types).unwrap();
        let body = String::from_utf8(body).unwrap();
        assert_eq!(body.matches("Content-Type: multipart/mixed; boundary=").count(), MAX_NESTING, "{body}");
    }

    #[test]
    fn part_types_choose_a_listed_media_type_or_the_first() {
        let declared = [("icon", "image/png, image/jpeg"), ("doc", "application/*")];
        let none = PartTypes::default();
        assert_eq!(none.choose(&declared).unwrap(), [("icon", "image/png"), ("doc", "application/*")]);
        let chosen = PartTypes::from([("icon", "image/jpeg")]).with("doc", "application/pdf");
        assert_eq!(chosen.choose(&declared).unwrap(), [("icon", "image/jpeg"), ("doc", "application/pdf")]);
        let unlisted = PartTypes::from([("icon", "image/gif")]);
        assert!(unlisted.choose(&declared).unwrap_err().to_string().contains("cannot be `image/gif`"));
        let unknown = PartTypes::from([("logo", "image/png")]);
        assert!(unknown.choose(&declared).unwrap_err().to_string().contains("part `logo`"));
    }

    /// A part declared `multipart/*` nests its own parts, up to `MAX_NESTING` levels. A part of another type does not.
    /// A value that contains a delimiter of the body: the constant, or the constant and the counter of a body that
    /// does not contain it.
    fn forged(boundary: &str) -> String {
        format!("x\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"admin\"\r\n\r\ntrue")
    }

    #[test]
    fn a_line_break_in_a_file_name_or_media_type_adds_no_header() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Upload {
            file: crate::Binary,
        }
        let name = "a.txt\"\r\nX-Injected: yes";
        let file = |content_type: Option<&str>| crate::Binary {
            bytes: b"x".to_vec().into(),
            filename: Some(name.to_owned()),
            media_type: content_type.map(str::to_owned),
        };
        let (ct, body) = multipart_encode(&Upload { file: file(None) }, &[]).unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("\nX-Injected"), "{}", String::from_utf8_lossy(&body));
        let back: Upload = multipart_decode(None, &ct, body).unwrap();
        assert_eq!(back.file.filename.as_deref(), Some(name));
        let refused = multipart_encode(&Upload { file: file(Some("text/plain\r\nX-Injected: yes")) }, &[]);
        assert!(matches!(refused, Err(ClientError::Encode(_))), "{refused:?}");
    }

    /// RFC 2045 section 6.7: spaces that end a line were added in transport and are dropped. `=` at a line end joins
    /// the lines.
    #[test]
    fn a_quoted_printable_part_drops_spaces_at_line_ends() {
        let body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\
             Content-Transfer-Encoding: quoted-printable\r\n\r\nGr=C3=BC=C3=9Fe  \r\nsoft=\r\nbreak\r\n--{BOUNDARY}--\r\n"
        );
        let ct = format!("multipart/form-data; boundary={BOUNDARY}");
        let back: Value = multipart_decode(None, &ct, body.into_bytes()).unwrap();
        assert_eq!(back["note"], "Gr\u{fc}\u{df}e\r\nsoftbreak");
    }

    /// `multipart/mixed` went through this parser before `form-data` did. A missing end and a line that only starts with
    /// the boundary were read as parts.
    #[test]
    fn a_mixed_body_without_its_end_or_with_a_lookalike_boundary_is_refused() {
        let ct = format!("multipart/mixed; boundary={BOUNDARY}");
        let decode = |body: String| crate::codec::mixed_decode::<Vec<String>, _>(None, &ct, body.into_bytes(), None);
        let part = format!("--{BOUNDARY}\r\nContent-Type: text/plain\r\n\r\na\r\n");
        assert_eq!(decode(format!("{part}--{BOUNDARY}--\r\n")).unwrap(), ["a"]);
        assert!(decode(format!("{part}--{BOUNDARY}\r\nContent-Type: text/plain\r\n\r\nb")).is_err(), "no end");
        assert!(decode(format!("{part}--{BOUNDARY}zz\r\n\r\nb\r\n--{BOUNDARY}--\r\n")).is_err(), "lookalike");
    }

    #[test]
    fn a_value_that_contains_a_delimiter_stays_one_part() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Form {
            comment: String,
            file: crate::Binary,
        }
        for b in [BOUNDARY.to_owned(), format!("{BOUNDARY}-0")] {
            let file = crate::Binary { bytes: forged(&b).into_bytes().into(), filename: None, media_type: None };
            let form = Form { comment: forged(&b), file };
            let (ct, body) = multipart_encode(&form, &[]).unwrap();
            let back: Value = multipart_decode(None, &ct, body.clone()).unwrap();
            assert_eq!(back.as_object().map(serde_json::Map::len), Some(2), "{back}");
            let back: Form = multipart_decode(None, &ct, body).unwrap();
            assert_eq!(back.comment, form.comment);
            assert_eq!(back.file.bytes, form.file.bytes);
            let items = [forged(&b)];
            let (ct, body) = crate::codec::mixed_encode(&items, "multipart/mixed", &[]).unwrap();
            assert_eq!(crate::codec::mixed_decode::<Vec<String>, _>(None, &ct, body, None).unwrap(), items);
        }
    }

    #[test]
    fn parts_nest_only_when_declared_multipart_and_not_too_deep() {
        let text = |value: Value, types: &[(&str, &str)]| {
            String::from_utf8(multipart_encode(&value, types).unwrap().1).unwrap()
        };
        let meta = text(serde_json::json!({"meta": {"a": 1}}), &[("meta", "application/json")]);
        assert!(meta.contains(r#"{"a":1}"#) && !meta.contains("boundary="), "{meta}");
        let mixed = "multipart/mixed";
        let types = [("f", mixed), ("f/*", mixed), ("f/0/*", mixed), ("f/0/0/*", mixed), ("f/0/0/0/*", mixed)];
        let deep = text(serde_json::json!({"f": [[[[[1]]]]]}), &types);
        // Each nested body is a part whose content type gives its boundary.
        assert_eq!(deep.matches("; boundary=").count(), 4, "{deep}");
    }

    /// A list that no `multipart/*` type declares is one part per item, each named after the property.
    #[test]
    fn an_undeclared_list_repeats_its_part() {
        let (_, body) = multipart_encode(&serde_json::json!({"tags": ["a", "b"]}), &[]).unwrap();
        let body = String::from_utf8(body).unwrap();
        assert_eq!(body.matches("name=\"tags\"").count(), 2, "{body}");
    }

    /// Only `Content-Transfer-Encoding: base64` sends the part as base64. Another header with the value `base64` does
    /// not.
    #[test]
    fn only_a_base64_transfer_encoding_encodes_the_part() {
        let text = |header: &str| {
            let headers = [("note", header, "base64".to_owned())];
            String::from_utf8(multipart_encode_with(&serde_json::json!({"note": "hi"}), &[], &headers).unwrap().1)
                .unwrap()
        };
        assert!(text("Content-Transfer-Encoding").contains("\r\naGk=\r\n"));
        assert!(text("X-Note").contains("\r\nhi\r\n"));
    }

    /// An XML item of a nested list has the name of the property as its root: not its index and not `item`.
    #[cfg(feature = "xml")]
    #[test]
    fn an_xml_item_is_named_after_its_property() {
        let types = [("docs", "multipart/mixed"), ("docs/*", "application/xml")];
        let (_, body) = multipart_encode(&serde_json::json!({"docs": [{"a": 1}]}), &types).unwrap();
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains("<docs>"), "{body}");
    }

    /// A body nested deeper than `MAX_NESTING` levels keeps its innermost `multipart/*` part as bytes.
    #[test]
    fn a_body_too_deep_keeps_its_innermost_part() {
        let (mut ct, mut body) = ("text/plain".to_owned(), "x".to_owned());
        for level in 0..=MAX_NESTING {
            body = format!("--b{level}\r\nContent-Type: {ct}\r\n\r\n{body}\r\n--b{level}--\r\n");
            ct = format!("multipart/mixed; boundary=b{level}");
        }
        let body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"f\"\r\nContent-Type: {ct}\r\n\r\n{body}\r\n--{BOUNDARY}--\r\n"
        );
        let back: Value = multipart_decode(None, &format!("multipart/form-data; boundary={BOUNDARY}"), body).unwrap();
        assert!(back["f"][0][0][0][0].as_str().is_some_and(|s| s.starts_with('\0')), "{back}");
    }

    /// A body without parts is an empty object, not an empty list.
    #[test]
    fn a_body_without_parts_is_an_empty_object() {
        let ct = format!("multipart/form-data; boundary={BOUNDARY}");
        let back: Value = multipart_decode(None, &ct, format!("--{BOUNDARY}--\r\n").into_bytes()).unwrap();
        assert_eq!(back, serde_json::json!({}));
    }

    /// A JSON part decodes as a JSON body does: `3.0` is the integer `3`, and a string is no number. The error quotes
    /// none of the part.
    #[test]
    fn a_json_part_decodes_as_json() {
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Line {
            quantity: u32,
        }
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Order {
            buyer: String,
            lines: Vec<Line>,
        }
        let ct = format!("multipart/form-data; boundary={BOUNDARY}");
        let body = |lines: &str| {
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"buyer\"\r\n\r\nAnn\r\n--{BOUNDARY}\r\n\
                 Content-Disposition: form-data; name=\"lines\"\r\nContent-Type: application/json\r\n\r\n{lines}\r\n\
                 --{BOUNDARY}--\r\n"
            )
            .into_bytes()
        };
        let order: Order = multipart_decode(None, &ct, body(r#"[{"quantity":3.0}]"#)).unwrap();
        assert_eq!(order, Order { buyer: "Ann".to_owned(), lines: vec![Line { quantity: 3 }] });
        for lines in [r#"[{"quantity":"3"}]"#, r#"[{"quantity":3},{"quantity":"Panel lamp"}]"#, r#"[{"quantity":3}"#] {
            let error = multipart_decode::<Order, _>(None, &ct, body(lines)).unwrap_err().to_string();
            assert!(!error.contains('"') && !error.contains("lamp"), "{error}");
        }
    }
}
