//! The encoding a media type refers to.

/// Encoding of a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// JSON Lines: `application/jsonl`, `ndjson` or `jsonlines`, also with an `x-` prefix.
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
        // An `x-` subtype is the unregistered name of the subtype without it (RFC 6838 section 3.4).
        let unregistered = m.strip_prefix("application/").map(|s| s.strip_prefix("x-").unwrap_or(s));
        match m.as_str() {
            _ if matches!(unregistered, Some("jsonl" | "ndjson" | "jsonlines")) => Self::JsonLines,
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
