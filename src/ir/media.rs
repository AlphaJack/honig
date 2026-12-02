//! Media types: how a body or message payload is encoded, and what of its schema each one checks.

use serde_json::Value;

use super::names::{Name, capitalize};
use super::types::{Builder, Kind, Ty};
use crate::json::join;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Encoding of a body.
pub(crate) enum MediaKind {
    /// JSON and `+json` types.
    Json,
    /// Text (`text/*` or XML) as a string.
    Text,
    /// Raw bytes (`application/octet-stream`, images, ...).
    Bytes,
    /// `application/x-www-form-urlencoded`.
    Form,
    /// `multipart/form-data`.
    Multipart,
    /// Other `multipart/*` types (`mixed` or `related`) with one part per array item.
    MultipartMixed,
    /// JSON Lines (`application/jsonl`).
    JsonLines,
    /// JSON text sequences (`application/json-seq` and `+json-seq`).
    JsonSeq,
    /// Server-Sent Events (`text/event-stream`).
    Sse,
    /// `application/xml`, `text/xml` and `+xml` for an object, a list or a value.
    Xml,
    /// `application/linkset` (RFC 9264): links in `Link` header syntax typed by their `+json` model.
    Linkset,
}

impl MediaKind {
    /// Classifies a media type (parameters ignored).
    pub(crate) fn of(media: &str) -> Self {
        let m = media.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        match m.as_str() {
            "application/jsonl" | "application/x-ndjson" | "application/x-jsonlines" | "application/jsonlines" => {
                Self::JsonLines
            }
            "application/json-seq" => Self::JsonSeq,
            // RFC 8091 structured syntax suffix: `application/geo+json-seq` is a JSON text sequence too.
            _ if m.ends_with("+json-seq") => Self::JsonSeq,
            "text/event-stream" => Self::Sse,
            "application/linkset" => Self::Linkset,
            "application/x-www-form-urlencoded" => Self::Form,
            "multipart/form-data" => Self::Multipart,
            _ if m.starts_with("multipart/") => Self::MultipartMixed,
            _ if m == "application/json" || m.ends_with("+json") || m.ends_with("/json") => Self::Json,
            _ if m.ends_with("/xml") || m.ends_with("+xml") => Self::Xml,
            // YAML is text, as `+yaml` (RFC 9512) says.
            _ if m.starts_with("text/") || m.ends_with("/yaml") || m.ends_with("+yaml") => Self::Text,
            _ => Self::Bytes,
        }
    }

    /// Returns whether the media type carries a list of items.
    pub(crate) fn is_sequence(self) -> bool {
        matches!(self, Self::JsonLines | Self::JsonSeq | Self::Sse)
    }

    /// Returns `multipart/*`: parts between the delimiters of a boundary.
    pub(crate) fn is_multipart(self) -> bool {
        matches!(self, Self::Multipart | Self::MultipartMixed)
    }
}

/// The keywords that the type of a schema carries for a string: a text body with one of them takes that type.
const TEXT_KEYWORDS: [&str; 5] = ["minLength", "maxLength", "pattern", "enum", "const"];

/// Is any of [`TEXT_KEYWORDS`] in `schema`, or a string `format` that a type parses?
pub(crate) fn limits_text(schema: Option<&Value>) -> bool {
    schema.is_some_and(|s| {
        TEXT_KEYWORDS.iter().any(|k| s.get(*k).is_some())
            || s.get("format").and_then(Value::as_str).and_then(crate::ir::types::string_format).is_some()
    })
}

/// Warns about each of [`TEXT_KEYWORDS`] in the schema of a binary body: the body is bytes, which no check of the keyword
/// reads.
pub(crate) fn unchecked_keywords(b: &mut Builder<'_>, kind: MediaKind, schema: Option<&Value>, ptr: &str, media: &str) {
    // A text body is a string: no check reads a schema of another type against it.
    if kind == MediaKind::Text
        && let Some(t) = schema.and_then(|s| s.get("type")).and_then(Value::as_str).filter(|t| *t != "string")
    {
        b.diags.warning(join(ptr, "type"), format!("a `{media}` body is text: it is not checked as `{t}`"));
    }
    if kind != MediaKind::Bytes {
        return;
    }
    for key in TEXT_KEYWORDS.iter().filter(|k| schema.is_some_and(|s| s.get(**k).is_some())) {
        b.diags.warning(join(ptr, key), format!("`{key}` is not checked on a `{media}` body: it is bytes"));
    }
}

/// The root element of an XML body that is no object: a list with one child element per item, or a value as its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XmlRoot {
    /// Element name of the root.
    pub name: String,
    /// Namespace URI of the root.
    pub namespace: Option<String>,
    /// Namespace prefix of the root.
    pub prefix: Option<String>,
    /// Element name of each item of a list. None: the value is the text of the root.
    pub item: Option<String>,
}

/// Returns `ty` when XML maps it: an object, a list of objects or values, or a value. Anything else stays the raw text,
/// `None`, with a warning unless the schema asks for text or bytes or says nothing.
pub(crate) fn xml_ty(b: &mut Builder<'_>, ty: Ty, ptr: &str, media: &str) -> Option<Ty> {
    let t = b.unaliased(&ty);
    let why = if matches!(t, Ty::String | Ty::Any | Ty::Bytes | Ty::Binary) {
        return None;
    } else if b.is_struct(t) || is_value(b, t) || is_list(b, t) {
        return Some(ty);
    } else if matches!(t, Ty::Map(_)) {
        "is an object with no properties: its schema names none of its elements, so it"
    } else if is_string(b, t) {
        "is a string: it"
    } else if matches!(t, Ty::Named(id) if matches!(b.defs[id.0].kind, Kind::Union(_))) {
        "can be one of several types: it"
    } else {
        "is no object, list or value: it"
    };
    b.diags.warning(join(ptr, "schema"), format!("a `{media}` body {why} stays the raw text of the document"));
    None
}

/// Returns whether `ty` is a list of objects, values or strings: one element per item.
fn is_list(b: &Builder<'_>, ty: &Ty) -> bool {
    matches!(ty, Ty::Vec(item) | Ty::Array(item, _) if b.is_struct(item) || is_value(b, item) || is_string(b, item))
}

/// Returns whether `ty` is a value that is no string: the text of an element converts to it.
fn is_value(b: &Builder<'_>, ty: &Ty) -> bool {
    match b.unaliased(ty) {
        Ty::Bool
        | Ty::I8
        | Ty::I16
        | Ty::I32
        | Ty::I64
        | Ty::U8
        | Ty::U16
        | Ty::U32
        | Ty::U64
        | Ty::F32
        | Ty::F64
        | Ty::Decimal
        | Ty::Decimal128
        | Ty::Format(_) => true,
        Ty::Named(id) => match &b.defs[id.0].kind {
            Kind::StrEnum(_) | Kind::IntEnum(_) => true,
            Kind::Checked(c) => c.base != Ty::String,
            Kind::Struct(_) | Kind::Union(_) | Kind::Alias(_) | Kind::Newtype(_) | Kind::Const(_) | Kind::Pending => {
                false
            }
        },
        Ty::String
        | Ty::Bytes
        | Ty::Binary
        | Ty::Any
        | Ty::Unit
        | Ty::Vec(_)
        | Ty::Array(..)
        | Ty::Tuple(_)
        | Ty::Map(_)
        | Ty::Option(_)
        | Ty::Indirect(_) => false,
    }
}

/// Returns whether `ty` is a string, with or without keywords that its type checks.
fn is_string(b: &Builder<'_>, ty: &Ty) -> bool {
    let t = b.unaliased(ty);
    *t == Ty::String
        || matches!(t, Ty::Named(id) if matches!(&b.defs[id.0].kind, Kind::Checked(c) if c.base == Ty::String))
}

/// Returns the [`XmlRoot`] of an XML body of type `ty` and `schema` that is no object. A schema without `xml.name` that
/// is no component gets the name of its inline type, `hint`, with a warning.
pub(crate) fn xml_root(
    b: &mut Builder<'_>,
    ty: &Ty,
    schema: Option<&Value>,
    ptr: &str,
    hint: &Name,
) -> Option<XmlRoot> {
    let t = b.unaliased(ty);
    if b.is_struct(t) {
        return None;
    }
    let list = matches!(t, Ty::Vec(_) | Ty::Array(..));
    let xml = schema.map(|s| b.root_xml(s)).unwrap_or_default();
    let component = schema
        .and_then(|s| s.get("$ref"))
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix("#/components/schemas/"))
        .map(|c| Name::new(&crate::json::unescape_token(c)));
    let name = match (xml.name, component) {
        (Some(n), _) => n,
        (None, Some(c)) => pascal(&c),
        (None, None) => {
            let name = pascal(hint);
            let what = if list { "list" } else { "value" };
            b.diags.warning(
                join(ptr, "schema"),
                format!("an XML {what} has no root name: honig writes `<{name}>`. Set `xml.name` to choose it"),
            );
            name
        }
    };
    let item = list.then(|| xml.item.unwrap_or_else(|| name.clone()));
    Some(XmlRoot { name, namespace: xml.namespace, prefix: xml.prefix, item })
}

/// Returns the words of `n` each with a capital, as an element name.
fn pascal(n: &Name) -> String {
    n.words().iter().map(|w| capitalize(w)).collect()
}

#[cfg(test)]
mod tests {
    use super::MediaKind;

    /// A string property and a body agree on which media types are bytes.
    #[test]
    fn a_property_and_a_body_agree_on_bytes() {
        for (media, bytes) in
            [("application/vnd.x+yaml", false), ("application/notjson", true), ("image/png", true), ("text/csv", false)]
        {
            assert_eq!(MediaKind::of(media) == MediaKind::Bytes, bytes, "{media}");
            assert_eq!(crate::ir::types::binary_media(media), bytes, "{media}");
        }
    }

    /// The sequential JSON of the media-type registry with the `+json-seq` suffix of RFC 8091.
    #[test]
    fn sequential_json_media_types_are_sequences() {
        for (media, kind) in [
            ("application/json-seq", MediaKind::JsonSeq),
            ("application/geo+json-seq", MediaKind::JsonSeq),
            ("application/vnd.example+json-seq; charset=utf-8", MediaKind::JsonSeq),
            ("application/jsonl", MediaKind::JsonLines),
            ("application/x-ndjson", MediaKind::JsonLines),
            ("application/geo+json", MediaKind::Json),
        ] {
            assert_eq!(MediaKind::of(media), kind, "{media}");
            assert_eq!(MediaKind::of(media).is_sequence(), kind != MediaKind::Json, "{media}");
        }
    }
}
