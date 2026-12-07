//! `multipart/form-data` bodies and parsing the parts of any `multipart/*` body.

use std::fmt::Write as _;

use bytes::Bytes;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::base64::base64;
use crate::binary::{raw_mark, raw_part, raw_parts};
use crate::json::push_multi;
use crate::json::to_value;
#[cfg(feature = "xml")]
use crate::media::is_xml_media;
use crate::media::media_essence;
use crate::params::{key_order, ordered};
use crate::text::{decode_err, push_all};
use crate::{ClientError, base64::unbase64_mime, coerce::Coerce};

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
    ct.trim_start().to_ascii_lowercase().starts_with("multipart/")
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
fn quote(name: &str) -> std::borrow::Cow<'_, str> {
    if name.contains(['"', '\r', '\n']) {
        name.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A").into()
    } else {
        name.into()
    }
}

/// Returns a `name` or `filename` that the encoder escaped as it was given.
fn unquote(n: &str) -> String {
    if n.contains('%') { n.replace("%22", "\"").replace("%0D", "\r").replace("%0A", "\n") } else { n.to_owned() }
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
        return Ok((d.to_owned(), crate::xml_tree::xml_document(root, x)?, PartKind::Field));
    }
    let (ct, data, file) = match x {
        Value::String(s) => match raw_part(s) {
            Some(raw) => {
                let ct = raw.content_type.unwrap_or_else(|| "application/octet-stream".to_owned());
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
pub fn multipart_decode<T: DeserializeOwned>(
    status: Option<u16>,
    content_type: &str,
    body: impl Into<Bytes>,
) -> Result<T, ClientError> {
    let body = body.into();
    raw_parts(|| multipart_decode_in(status, content_type, &body))
}

/// Returns [`multipart_decode`] inside its conversion.
fn multipart_decode_in<T: DeserializeOwned>(
    status: Option<u16>,
    content_type: &str,
    body: &Bytes,
) -> Result<T, ClientError> {
    let boundary =
        boundary_of(content_type).ok_or_else(|| decode_err(status, body, "multipart body without boundary"))?;
    let value = parts_value(body, &boundary, 0).map_err(|e| decode_err(status, body, e))?;
    raw_parts(|| T::deserialize(Coerce(value))).map_err(|e| decode_err(status, body, e))
}

/// Returns the `key` parameter of a header value such as `boundary` or `name`, without its quotes. Spaces may surround
/// the `=`. A `;` inside quotes belongs to the value. A backslash is a plain character: a browser escapes no byte of a
/// name but LF, CR and `"`, and those as `%0A`, `%0D` and `%22` (WHATWG HTML, multipart/form-data encoding algorithm).
fn parameter(value: &str, key: &str) -> Option<String> {
    let mut quoted = false;
    value
        .split(|c| {
            quoted ^= c == '"';
            c == ';' && !quoted
        })
        .find_map(|p| {
            let (k, v) = p.split_once('=')?;
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            k.trim().eq_ignore_ascii_case(key).then(|| v.to_owned())
        })
}

/// Returns the `boundary` parameter of a `multipart/*` content type.
pub(crate) fn boundary_of(content_type: &str) -> Option<String> {
    parameter(content_type, "boundary")
}

/// One part of a multipart body.
pub(super) struct Part {
    /// Its headers with lowercase names.
    headers: Vec<(String, String)>,
    /// The `name` of its `Content-Disposition`.
    name: Option<String>,
    /// The `filename` of its `Content-Disposition`.
    filename: Option<String>,
    pub(super) data: Bytes,
}

impl Part {
    /// Returns the value of header `key` if it is text.
    pub(super) fn header(&self, key: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }
}

/// Returns every part of a multipart body. A part may have no headers at all. Then it is `text/plain` (RFC 2046 section
/// 5.1.1). Errors: the body does not end with the closing delimiter of this boundary.
pub(super) fn parts(body: &Bytes, boundary: &str) -> Result<Vec<Part>, String> {
    let mut parts = positional_parts(body, boundary)?;
    for part in &mut parts {
        transfer_decode(part)?;
    }
    Ok(parts)
}

/// Returns the bytes of a part sent with `Content-Transfer-Encoding: base64` or `quoted-printable`, decoded. In 3.2
/// `contentEncoding` on a multipart field means that header. `7bit`, `8bit` and `binary` are as sent.
pub(super) fn transfer_decode(part: &mut Part) -> Result<(), String> {
    let Some(cte) = part.header("content-transfer-encoding").map(|v| v.trim().to_ascii_lowercase()) else {
        return Ok(());
    };
    part.data = match cte.as_str() {
        "base64" => unbase64_mime(&part.data).ok_or("a base64 part is not base64")?.into(),
        "quoted-printable" => {
            match encodify::qp::BODY
                .decode(&part.data)
                .map_err(|e| format!("a quoted-printable part is not quoted-printable: {e}"))?
            {
                std::borrow::Cow::Borrowed(_) => return Ok(()),
                std::borrow::Cow::Owned(data) => data.into(),
            }
        }
        _ => return Ok(()),
    };
    Ok(())
}

/// Returns the parts between each `--boundary` line and the next up to the closing `--boundary--`. Spaces and tabs may
/// follow a delimiter (RFC 2046 section 5.1.1). Errors: a line starts with `--boundary` and something else, or the
/// closing delimiter is missing.
fn positional_parts(body: &Bytes, boundary: &str) -> Result<Vec<Part>, String> {
    let delim = ["--", boundary].concat();
    // A delimiter starts the body or a line.
    let starts: Vec<usize> = memchr::memmem::find_iter(body, delim.as_bytes())
        .filter(|at| *at == 0 || at.checked_sub(2).is_some_and(|start| body.get(start..*at) == Some(b"\r\n")))
        .collect();
    let mut out = vec![];
    for (i, at) in starts.iter().enumerate() {
        let after = body.get(at + delim.len()..).unwrap_or_default();
        if after.starts_with(b"--") {
            return Ok(out);
        }
        let Some(next) = starts.get(i + 1) else { break };
        let chunk = body.get(at + delim.len()..*next).unwrap_or_default();
        let Some(chunk) = unpad(chunk).strip_prefix(b"\r\n") else {
            return Err(format!("a line starts with `--{boundary}` but is not a delimiter"));
        };
        // The line ending before the next delimiter belongs to it.
        out.push(positional_part(&body.slice_ref(chunk.strip_suffix(b"\r\n").unwrap_or(chunk)))?);
    }
    Err(format!("the body does not end with `--{boundary}--`"))
}

/// Returns `text` without the spaces and tabs that start it: the transport padding after a delimiter.
fn unpad(text: &[u8]) -> &[u8] {
    let padding = text.iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
    text.get(padding..).unwrap_or_default()
}

/// Returns the part of `chunk`: its headers, a blank line and its bytes, or its bytes alone after a blank line.
pub(super) fn positional_part(chunk: &Bytes) -> Result<Part, String> {
    let (head, data) = match chunk.strip_prefix(b"\r\n") {
        Some(data) => (&b""[..], data),
        None => match memchr::memmem::find(chunk, b"\r\n\r\n") {
            Some(end) => {
                (chunk.get(..end).unwrap_or_default(), chunk.get(end + "\r\n\r\n".len()..).unwrap_or_default())
            }
            None => (&chunk[..], &b""[..]),
        },
    };
    let headers: Vec<(String, String)> = std::str::from_utf8(head)
        .map_err(|e| format!("the headers of a part are not UTF-8: {e}"))?
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let disposition = headers.iter().find(|(k, _)| k == "content-disposition").map(|(_, v)| v.as_str());
    let param = |key: &str| disposition.and_then(|d| parameter(d, key)).map(|n| unquote(&n));
    let (name, filename) = (param("name"), param("filename"));
    Ok(Part { headers, name, filename, data: chunk.slice_ref(data) })
}

/// Returns the parts of a multipart body. That is an object of the named ones or else a list.
/// A `multipart/*` part is decoded in the same way one level down.
fn parts_value(body: &Bytes, boundary: &str, depth: usize) -> Result<Value, String> {
    let mut named = Map::new();
    let mut list = vec![];
    for part in parts(body, boundary)? {
        let raw_type = part.header("content-type").unwrap_or("");
        let part_type = raw_type.to_ascii_lowercase();
        let nested = is_multipart(&part_type).then(|| boundary_of(raw_type)).flatten().filter(|_| depth < MAX_NESTING);
        let value = if let Some(b) = nested {
            parts_value(&part.data, &b, depth + 1)?
        } else {
            let textual = part_type.is_empty() || part_type.starts_with("text/") || part_type.contains("json");
            // A file or a binary part is never text: no UTF-8 pass over its bytes.
            let text = (textual && part.filename.is_none()).then(|| crate::text::utf8(&part.data)).flatten();
            match text {
                Some(text) => Value::String(text.to_owned()),
                None => Value::String(raw_mark(
                    &part.data,
                    part.filename.as_deref(),
                    Some(raw_type).filter(|t| !t.is_empty()),
                )),
            }
        };
        match part.name {
            Some(name) => push_multi(&mut named, name, value),
            None => list.push(value),
        }
    }
    Ok(if named.is_empty() && !list.is_empty() { Value::Array(list) } else { Value::Object(named) })
}

/// Returns the `header` of the first `multipart/form-data` part named `name`.
pub fn part_header(content_type: &str, body: &[u8], name: &str, header: &str) -> Option<String> {
    parts(&Bytes::copy_from_slice(body), &boundary_of(content_type)?)
        .ok()?
        .into_iter()
        .find(|p| p.name.as_deref() == Some(name))
        .and_then(|p| p.header(header).map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            content_type: content_type.map(str::to_owned),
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

    /// A part as both parsers see it: name, file name, headers and bytes.
    type Seen = (Option<String>, Option<String>, Vec<(String, String)>, Vec<u8>);

    /// The parts of a `form-data` body as `multer` reads them. It parsed them before.
    fn multer_parts(body: &[u8], boundary: &str) -> Option<Vec<Seen>> {
        let chunk = futures_util::stream::iter([Ok::<_, std::convert::Infallible>(Bytes::copy_from_slice(body))]);
        let mut form = multer::Multipart::new(chunk, boundary);
        crate::block_on(async {
            let mut out = vec![];
            while let Some(field) = form.next_field().await.ok()? {
                let name = field.name().map(unquote);
                let filename = field.file_name().map(unquote);
                let headers = field
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.as_str().to_owned(), String::from_utf8_lossy(v.as_bytes()).trim().to_owned()))
                    .collect();
                out.push((name, filename, headers, field.bytes().await.ok()?.to_vec()));
            }
            Some(out)
        })
    }

    fn own_parts(body: &[u8], boundary: &str) -> Option<Vec<Seen>> {
        let parts = positional_parts(&Bytes::copy_from_slice(body), boundary).ok()?;
        Some(parts.into_iter().map(|p| (p.name, p.filename, p.headers, p.data.to_vec())).collect())
    }

    /// A quoted parameter as a browser sends it, or a bare token.
    fn param_value() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        prop_oneof![
            // A browser sends `"` as `%22`. `multer` reads a quote after a backslash as escaped and looks for `name`
            // inside other quoted values: neither a trailing backslash nor `name` is generated.
            "[a-zA-Z0-9 ;=\\\\é你_.-]{0,8}"
                .prop_filter("no trailing backslash, no `name`", |v| !v.ends_with('\\') && !v.contains("name"))
                .prop_map(|v| format!("\"{v}\"")),
            "[a-zA-Z0-9_.-]{1,8}",
        ]
    }

    fn form_part() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
        use proptest::prelude::*;
        let content_type =
            prop::option::of(prop::sample::select(vec!["text/plain", "application/octet-stream", "image/png"]));
        let data = prop::collection::vec(prop::sample::select(b"ab-\r\n \t=\"".to_vec()), 0..40);
        (param_value(), prop::option::of(param_value()), content_type, data).prop_map(|(name, file, ct, data)| {
            let mut part = format!("Content-Disposition: form-data; name={name}").into_bytes();
            if let Some(file) = file {
                part.extend(format!("; filename={file}").into_bytes());
            }
            if let Some(ct) = ct {
                part.extend(format!("\r\nContent-Type: {ct}").into_bytes());
            }
            part.extend(b"\r\n\r\n");
            part.extend(data);
            part
        })
    }

    proptest::proptest! {
        /// Random `form-data` bodies, padded, with a preamble, cut short or with a line that only starts with the
        /// boundary: the own parser and `multer` give the same parts or both an error.
        #[test]
        fn form_data_parts_match_multer(
            boundary in "[a-zA-Z0-9'()+_,./:=?-]{1,20}",
            parts in proptest::collection::vec(form_part(), 0..4),
            padding in proptest::sample::select(vec!["", " ", "\t ", "  \t"]),
            preamble in proptest::sample::select(vec!["", "\r\n", "ignored\r\n"]),
            lookalike in proptest::bool::weighted(0.1),
            cut in proptest::option::weighted(0.2, 0..400_usize),
        ) {
            // RFC 2046 section 5.1.1: the boundary appears in no part. Where it does, the two parsers may split it
            // differently and both be right.
            let delimiter = format!("--{boundary}");
            proptest::prop_assume!(parts.iter().all(|p| memchr::memmem::find(p, delimiter.as_bytes()).is_none()));
            let mut body = preamble.as_bytes().to_vec();
            for part in &parts {
                body.extend(format!("--{boundary}{padding}\r\n").into_bytes());
                body.extend(part);
                body.extend(b"\r\n");
            }
            if lookalike {
                body.extend(format!("--{boundary}zz\r\n\r\nx\r\n").into_bytes());
            }
            body.extend(format!("--{boundary}--{padding}\r\n").into_bytes());
            if let Some(cut) = cut {
                body.truncate(cut);
            }
            proptest::prop_assert_eq!(own_parts(&body, &boundary), multer_parts(&body, &boundary), "{}", String::from_utf8_lossy(&body));
        }
    }

    /// The `Content-Disposition` cases of the tests of `multer`, which parsed `form-data` before. Its `\"` escapes are
    /// replaced by names that end in a backslash: a browser sends a backslash as it is.
    #[test]
    fn disposition_parameters_match_multer() {
        let cases: [(&str, Option<&str>, Option<&str>); 22] = [
            (r#"form-data; name="my_field""#, Some("my_field"), None),
            ("form-data; name=my_field  ", Some("my_field"), None),
            ("form-data; name  =  my_field  ", Some("my_field"), None),
            ("form-data; name  =  ", Some(""), None),
            (r#"form-data; name="my_field"; filename="file abc.txt""#, Some("my_field"), Some("file abc.txt")),
            ("form-data; name=\"你好\"; filename=\"file abc.txt\"", Some("你好"), Some("file abc.txt")),
            ("form-data; name=\"কখগ\"; filename=\"你好.txt\"", Some("কখগ"), Some("你好.txt")),
            (r#"form-data; filename="file-name.txt""#, None, Some("file-name.txt")),
            ("form-data; filename=\"কখগ-你好.txt\"", None, Some("কখগ-你好.txt")),
            ("form-data; filename=file-name.txt; name=file", Some("file"), Some("file-name.txt")),
            (r#"form-data; filename="file-name.txt"; name="file""#, Some("file"), Some("file-name.txt")),
            ("form-data; filename=\"你好.txt\"; name=\"কখগ\"", Some("কখগ"), Some("你好.txt")),
            ("form-data; name=my_field", Some("my_field"), None),
            ("form-data; name=my_field; filename=file-name.txt", Some("my_field"), Some("file-name.txt")),
            (r#"form-data; name="my;f;ield""#, Some("my;f;ield"), None),
            (r#"form-data; name=my_field; filename = "file;name.txt""#, Some("my_field"), Some("file;name.txt")),
            ("form-data; name=; filename=filename.txt", Some(""), Some("filename.txt")),
            (r#"form-data; name=";"; filename=";""#, Some(";"), Some(";")),
            (r#"form-data; name="f"; filename="a\""#, Some("f"), Some(r"a\")),
            (r#"form-data; filename="a\"; name="f""#, Some("f"), Some(r"a\")),
            (r#"form-data; name="f"; filename="a;b.txt""#, Some("f"), Some("a;b.txt")),
            (r#"form-data; NAME="f""#, Some("f"), None),
        ];
        for (disposition, name, filename) in cases {
            assert_eq!(parameter(disposition, "name").as_deref(), name, "{disposition}");
            assert_eq!(parameter(disposition, "filename").as_deref(), filename, "{disposition}");
        }
    }

    /// The bodies of the tests of `multer`: preambles, transport padding and a line that only starts with the boundary.
    #[test]
    fn bodies_match_multer() {
        let two = "--X-BOUNDARY\r\nContent-Disposition: form-data; name=\"my_text_field\"\r\n\r\nabcd\r\n--X-BOUNDARY\r\n\
                   Content-Disposition: form-data; name=\"my_file_field\"; filename=\"a-text-file.txt\"\r\n\
                   Content-Type: text/plain\r\n\r\nHello world\nHello\r\nWorld\rAgain\r\n--X-BOUNDARY--\r\n";
        let parsed = parts(&two.into(), "X-BOUNDARY").unwrap();
        assert_eq!(
            parsed.iter().map(|p| p.name.as_deref()).collect::<Vec<_>>(),
            [Some("my_text_field"), Some("my_file_field")]
        );
        assert_eq!(parsed[1].filename.as_deref(), Some("a-text-file.txt"));
        assert_eq!(parsed[1].header("content-type"), Some("text/plain"));
        assert_eq!(&parsed[1].data[..], b"Hello world\nHello\r\nWorld\rAgain");
        assert_eq!(parts(&Bytes::from_static(b"--X-BOUNDARY--\r\n"), "X-BOUNDARY").unwrap().len(), 0);
        let padded = two
            .replacen("--X-BOUNDARY\r\n", "--X-BOUNDARY \t \r\n", 1)
            .replace("--X-BOUNDARY--\r\n", "--X-BOUNDARY--\t\t\r\n");
        assert_eq!(parts(&padded.clone().into(), "X-BOUNDARY").unwrap().len(), 2);
        let lookalike = padded.replacen("\r\n--X-BOUNDARY\r\n", "\r\n--X-BOUNDARYzz     \r\n", 1);
        assert!(parts(&lookalike.into(), "X-BOUNDARY").err().is_some_and(|e| e.contains("not a delimiter")));
        let one =
            "--X-BOUNDARY\r\nContent-Disposition: form-data; name=\"my_text_field\"\r\n\r\nabcd\r\n--X-BOUNDARY--\r\n";
        for preamble in ["ignored header\r\n", "\r\nignored header\r\n", "\r\n", "\r\n\r\n"] {
            let parsed = parts(&format!("{preamble}{one}").into(), "X-BOUNDARY").unwrap();
            assert_eq!(&parsed[0].data[..], b"abcd", "{preamble:?}");
        }
    }

    /// `multipart/mixed` went through this parser before `form-data` did. A missing end and a line that only starts with
    /// the boundary were read as parts.
    #[test]
    fn a_mixed_body_without_its_end_or_with_a_lookalike_boundary_is_refused() {
        let ct = format!("multipart/mixed; boundary={BOUNDARY}");
        let decode = |body: String| crate::codec::mixed_decode::<Vec<String>>(None, &ct, body.into_bytes(), None);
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
            let file = crate::Binary { bytes: forged(&b).into_bytes().into(), filename: None, content_type: None };
            let form = Form { comment: forged(&b), file };
            let (ct, body) = multipart_encode(&form, &[]).unwrap();
            let back: Value = multipart_decode(None, &ct, body.clone()).unwrap();
            assert_eq!(back.as_object().map(Map::len), Some(2), "{back}");
            let back: Form = multipart_decode(None, &ct, body).unwrap();
            assert_eq!(back.comment, form.comment);
            assert_eq!(back.file.bytes, form.file.bytes);
            let items = [forged(&b)];
            let (ct, body) = crate::codec::mixed_encode(&items, "multipart/mixed", &[]).unwrap();
            assert_eq!(crate::codec::mixed_decode::<Vec<String>>(None, &ct, body, None).unwrap(), items);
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
}
