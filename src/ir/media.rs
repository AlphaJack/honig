//! Media types: how a body or message payload is encoded, and what of its schema each one checks.

use serde_json::Value;

use super::names::Name;
use super::types::{Builder, Kind, Leaf, Ty};
use crate::json::Pointer;
use crate::json::join;

pub(crate) use super::encoding::MediaKind;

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
pub(crate) fn unchecked_keywords(
    b: &mut Builder<'_>,
    kind: MediaKind,
    schema: Option<&Value>,
    ptr: &Pointer,
    media: &str,
) {
    // A text body is a string: no check reads a schema of another type against it.
    if kind == MediaKind::Text
        && let Some(t) = schema.and_then(|s| s.get("type")).and_then(Value::as_str).filter(|t| *t != "string")
    {
        b.diags.warning(
            join(ptr, "type"),
            format!("a `{media}` body is text: it is not checked as `{t}`. Use `type: string`"),
        );
    }
    if kind != MediaKind::Bytes {
        return;
    }
    for key in TEXT_KEYWORDS.iter().filter(|k| schema.is_some_and(|s| s.get(**k).is_some())) {
        b.diags.warning(
            join(ptr, key),
            format!("`{key}` is not checked on a `{media}` body: it is bytes. Remove `{key}`"),
        );
    }
}

/// Returns the kind of a media type with an `itemSchema`, which describes each item of a sequence (OAS 3.2).
///
/// JSON and bytes become JSON lines: bytes with a warning that the newline framing is assumed. A kind that Honig
/// decodes as one value keeps its kind, with a warning that the `itemSchema` is not read.
pub(crate) fn sequence_kind(
    b: &mut Builder<'_>,
    kind: MediaKind,
    items: bool,
    ptr: &Pointer,
    media: &str,
) -> MediaKind {
    if !items {
        return kind;
    }
    let at = join(ptr, "itemSchema");
    match kind {
        MediaKind::Json => MediaKind::JsonLines,
        MediaKind::Bytes => {
            b.diags.warning(
                at,
                format!(
                    "`{media}` is read as JSON lines: its `itemSchema` makes it a sequence. Use `application/jsonl`"
                ),
            );
            MediaKind::JsonLines
        }
        MediaKind::Text | MediaKind::Xml | MediaKind::Form | MediaKind::Multipart | MediaKind::Linkset => {
            b.diags.warning(at, format!("`itemSchema` is not read: a `{media}` body is one value. Use `schema`"));
            kind
        }
        MediaKind::MultipartMixed | MediaKind::JsonLines | MediaKind::JsonSeq | MediaKind::Sse => kind,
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
pub(crate) fn xml_ty(b: &mut Builder<'_>, ty: Ty, ptr: &Pointer, media: &str) -> Option<Ty> {
    let t = b.unaliased(&ty);
    let why = if matches!(t, Ty::Leaf(Leaf::String | Leaf::Any | Leaf::Bytes | Leaf::Binary)) {
        return None;
    } else if b.is_struct(t) || is_value(b, t) || is_list(b, t) {
        return Some(ty);
    } else if matches!(t, Ty::Map(_)) {
        "is an object with no properties: its schema names none of its elements, so it"
    } else if is_string(b, t) {
        "is a string: it"
    } else if matches!(t, Ty::Named(id) if matches!(b.defs[id.index()].kind, Kind::Union(_))) {
        "can be one of several types: it"
    } else {
        "is no object, list or value: it"
    };
    b.diags.warning(
        join(ptr, "schema"),
        format!(
            "a `{media}` body {why} stays the raw text of the document. Use an object, list or value schema to decode \
             it"
        ),
    );
    None
}

/// Returns whether `ty` is a list of objects, values or strings: one element per item.
fn is_list(b: &Builder<'_>, ty: &Ty) -> bool {
    matches!(ty, Ty::Vec(item) | Ty::Array(item, _) if b.is_struct(item) || is_value(b, item) || is_string(b, item))
}

/// Returns whether `ty` is a value that is no string: the text of an element converts to it.
fn is_value(b: &Builder<'_>, ty: &Ty) -> bool {
    match b.unaliased(ty) {
        Ty::Leaf(
            Leaf::Bool | Leaf::Int(_) | Leaf::F32 | Leaf::F64 | Leaf::Decimal | Leaf::Decimal128 | Leaf::Format(_),
        ) => true,
        Ty::Named(id) => match &b.defs[id.index()].kind {
            Kind::StrEnum(_) | Kind::IntEnum(_) => true,
            Kind::Checked(c) => c.base != Ty::Leaf(Leaf::String),
            Kind::Struct(_)
            | Kind::Union(_)
            | Kind::Alias(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Pending => false,
        },
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Option(_) | Ty::Indirect(_) => false,
    }
}

/// Returns whether `ty` is a string, with or without keywords that its type checks.
fn is_string(b: &Builder<'_>, ty: &Ty) -> bool {
    let t = b.unaliased(ty);
    *t == Ty::Leaf(Leaf::String)
        || matches!(t, Ty::Named(id) if matches!(&b.defs[id.index()].kind, Kind::Checked(c) if c.base == Ty::Leaf(Leaf::String)))
}

/// Returns the [`XmlRoot`] of an XML body of type `ty` and `schema` that is no object. A schema without `xml.name` that
/// is no component gets the name of its inline type, `hint`, with a warning.
pub(crate) fn xml_root(
    b: &mut Builder<'_>,
    ty: &Ty,
    schema: Option<&Value>,
    ptr: &Pointer,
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
        (None, Some(c)) => c.pascal(),
        (None, None) => {
            let name = hint.pascal();
            let what = if list { "list" } else { "value" };
            b.diags.warning(
                join(ptr, "schema"),
                format!("an XML {what} has no root name: Honig writes `<{name}>`. Set `xml.name` to choose it"),
            );
            name
        }
    };
    let item = list.then(|| xml.item.unwrap_or_else(|| name.clone()));
    Some(XmlRoot { name, namespace: xml.namespace, prefix: xml.prefix, item })
}

#[cfg(test)]
mod tests {
    use super::MediaKind;
    use crate::json::Pointer;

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
            ("application/x-jsonl", MediaKind::JsonLines),
            ("application/ndjson", MediaKind::JsonLines),
            ("application/geo+json", MediaKind::Json),
        ] {
            assert_eq!(MediaKind::of(media), kind, "{media}");
            assert_eq!(MediaKind::of(media).is_sequence(), kind != MediaKind::Json, "{media}");
        }
    }

    /// A text body takes the type of its schema only when the type checks the text.
    #[test]
    fn only_keywords_on_text_limit_a_text_body() {
        assert!(!super::limits_text(None));
        assert!(!super::limits_text(Some(&serde_json::json!({"type": "string"}))));
        assert!(super::limits_text(Some(&serde_json::json!({"type": "string", "maxLength": 5}))));
        assert!(super::limits_text(Some(&serde_json::json!({"type": "string", "format": "date"}))));
    }

    /// A checked string in an XML body is a string: it stays the raw text of the document.
    #[test]
    fn a_checked_string_is_no_xml_value() {
        use crate::diag::Diagnostics;
        use crate::ir::names::Name;
        use crate::ir::names::Reserved;
        use crate::ir::types::{Builder, Ty};
        use crate::json::Doc;
        let doc = Doc::new(serde_json::json!({"openapi": "3.2.0", "components": {"schemas": {
            "Code": {"type": "string", "maxLength": 5}, "Count": {"type": "integer", "minimum": 1}}}}));
        let mut d = Diagnostics::default();
        let mut b = Builder::new(&doc, &mut d, Reserved::default());
        b.components();
        let mut component = |name: &str| {
            b.ty(
                &serde_json::json!({"$ref": format!("#/components/schemas/{name}")}),
                &Pointer::from_escaped("/body/schema"),
                &Name::new(name),
            )
        };
        let (code, count) = (component("Code"), component("Count"));
        assert!(matches!(code, Ty::Named(_)), "{code:?}");
        assert_eq!(super::xml_ty(&mut b, code, &Pointer::from_escaped("/body"), "application/xml"), None);
        assert_eq!(
            super::xml_ty(&mut b, count.clone(), &Pointer::from_escaped("/body"), "application/xml"),
            Some(count)
        );
    }
}
