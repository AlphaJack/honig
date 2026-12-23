//! The event stream format of WHATWG (`text/event-stream`): the bytes of a stream split into events and their fields.

use std::borrow::Cow;
use std::fmt;

/// A field that no parser parses back as written.
#[derive(Debug)]
pub(crate) struct FieldError {
    key: String,
    value: String,
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "an event's `{}` cannot contain a line break or a NUL: {:?}", self.key, self.value)
    }
}

/// Appends each piece of text.
pub(crate) fn push_text(out: &mut Vec<u8>, pieces: &[&str]) {
    for p in pieces {
        out.extend_from_slice(p.as_bytes());
    }
}

/// Writes one field. A `data` value goes line by line. Any other value goes on its one line.
/// Errors: an `id` or `event` with a line break or an `id` with a NUL. No parser parses these back as written.
pub(crate) fn push_field(out: &mut Vec<u8>, key: &str, value: &str) -> Result<(), FieldError> {
    if key != "data" && (value.contains(['\r', '\n']) || (key == "id" && value.contains('\0'))) {
        return Err(FieldError { key: key.to_owned(), value: value.to_owned() });
    }
    for line in text_lines(value) {
        push_text(out, &[key, ": ", line, "\n"]);
    }
    Ok(())
}

/// Returns the lines of `text` split at `\r\n`, `\n` or `\r` as a parser splits them. Empty lines are kept.
pub(crate) fn text_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let Some(end) = memchr::memchr2(b'\r', b'\n', text.as_bytes()) else {
            rest = None;
            return Some(text);
        };
        let ending = if text.as_bytes().get(end..end + 2) == Some(b"\r\n") { 2 } else { 1 };
        rest = text.get(end + ending..);
        text.get(..end)
    })
}

/// Returns `bytes` as text, borrowed when they are UTF-8. `from_utf8` checks ASCII a word at a time, where
/// `from_utf8_lossy` checks each byte, so an invalid record alone pays for the lossy copy.
pub(crate) fn sse_text(bytes: &[u8]) -> Cow<'_, str> {
    std::str::from_utf8(bytes).map_or_else(|_| String::from_utf8_lossy(bytes), Cow::Borrowed)
}

/// Returns the end of the first event in `buf` and how much to consume with its
/// blank line. A blank line is a line ending (`\r\n`, `\n` or `\r`) right after another
/// (WHATWG "Parsing an event stream"). A trailing `\r` may be the start of
/// `\r\n`. It stays undecided until `done`.
///
/// The search starts at `from`. It must be where an earlier search of the same buffer stopped. Without a boundary
/// the error is that position. So a stream scans each byte once however its chunks arrive.
pub(crate) fn sse_boundary(buf: &[u8], from: usize, done: bool) -> Result<(usize, usize), usize> {
    // The length of a line ending. `None` when it is not one or not decided yet.
    let eol = |i: usize| -> Option<usize> {
        match (buf.get(i), buf.get(i + 1)) {
            (Some(b'\r'), Some(b'\n')) => Some(2),
            (Some(b'\r'), None) if !done => None,
            (Some(b'\r' | b'\n'), _) => Some(1),
            _ => None,
        }
    };
    // Whether the bytes at `i` are too few to tell a line ending.
    let pending = |i: usize| i >= buf.len() || (!done && buf.get(i) == Some(&b'\r') && i + 1 == buf.len());
    let mut i = from;
    while i < buf.len() {
        match eol(i) {
            Some(n) => match eol(i + n) {
                Some(m) => return Ok((i, i + n + m)),
                // The line ending may still start the blank line: look at it again.
                None if pending(i + n) => return Err(i),
                None => i += n,
            },
            None if pending(i) => return Err(i),
            // Not a line ending: jump to the next byte that may start one.
            None => {
                let next = buf.get(i + 1..).and_then(|rest| memchr::memchr2(b'\r', b'\n', rest));
                i = next.map_or(buf.len(), |at| i + 1 + at);
            }
        }
    }
    Err(i)
}

/// Returns the lines of an event block split at `\r\n`, `\n` or `\r`, in one pass over the bytes. Empty lines are left
/// out.
fn sse_lines(block: &str) -> impl Iterator<Item = &str> {
    let mut rest = block;
    std::iter::from_fn(move || {
        loop {
            if rest.is_empty() {
                return None;
            }
            let end = memchr::memchr2(b'\r', b'\n', rest.as_bytes()).unwrap_or(rest.len());
            let (line, tail) = rest.split_at_checked(end).unwrap_or((rest, ""));
            // The `\n` of a `\r\n` is an empty line of its own.
            rest = tail.get(1..).unwrap_or_default();
            if !line.is_empty() {
                return Some(line);
            }
        }
    })
}

/// The fields of one event: `data` lines join with `\n`, the last `event` and `id` win, and `retry` is a number only when
/// all digits. Other fields and comments are ignored.
#[derive(Default, Clone)]
pub(crate) struct Fields<'a> {
    pub(crate) data: Option<Cow<'a, str>>,
    pub(crate) event: Option<&'a str>,
    /// The last `id` without a NUL: an empty one clears the last event ID.
    pub(crate) id: Option<&'a str>,
    /// The last `retry` that is all digits, in milliseconds.
    pub(crate) retry: Option<u64>,
}

impl<'a> Fields<'a> {
    /// Returns the fields of `block`. One `data` line is borrowed, not copied.
    pub(crate) fn of(block: &'a str) -> Self {
        let mut fields = Self::default();
        for line in sse_lines(block).filter(|l| !l.starts_with(':')) {
            let (k, v) = line.split_once(':').unwrap_or((line, ""));
            let v = v.strip_prefix(' ').unwrap_or(v);
            match k {
                "data" => match &mut fields.data {
                    Some(prev) => {
                        let prev = prev.to_mut();
                        prev.push('\n');
                        prev.push_str(v);
                    }
                    None => fields.data = Some(Cow::Borrowed(v)),
                },
                "event" => fields.event = Some(v),
                "id" if !v.contains('\0') => fields.id = Some(v),
                // A number too large for `u64` is ignored, as any other field that is not one. So is an empty one.
                "retry" if v.bytes().all(|b| b.is_ascii_digit()) => {
                    if let Ok(n) = v.parse::<u64>() {
                        fields.retry = Some(n);
                    }
                }
                _ => {}
            }
        }
        fields
    }
}

/// Returns the `data` of an event block with its lines joined with `\n`. It is the `data` of
/// [`Fields`] again, for the rare caller that gave its own away.
pub(crate) fn sse_data(block: &str) -> Option<String> {
    let lines: Vec<&str> = sse_lines(block)
        .map(|l| l.split_once(':').unwrap_or((l, "")))
        .filter(|(k, _)| *k == "data")
        .map(|(_, v)| v.strip_prefix(' ').unwrap_or(v))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Returns a field that `text/event-stream` defines. Every parser ignores other names. `EventSource` does too.
pub(crate) fn is_event_key(key: &str) -> bool {
    matches!(key, "data" | "event" | "id" | "retry")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_sets_the_last_event_id_and_retry_with_or_without_data() {
        let state = |block| {
            let f = Fields::of(block);
            (f.id, f.retry)
        };
        assert_eq!(state("id: 5\nretry: 10\nretry: x"), (Some("5"), Some(10)));
        assert_eq!(state("id\ndata: a"), (Some(""), None), "an empty id clears it");
        assert_eq!(state("id: a\0b\n: c"), (None, None), "an id with a NUL is ignored");
    }

    #[test]
    fn a_trailing_cr_waits_for_its_lf_while_streaming() {
        assert_eq!(sse_boundary(b"data: a\n\r", 0, false), Err(7), "may be \\r\\n");
        assert_eq!(sse_boundary(b"data: a\n\r", 0, true), Ok((7, 9)));
        assert_eq!(sse_boundary(b"data: a\n\r\nx", 0, false), Ok((7, 10)));
    }

    /// A `retry` with a sign is not all digits and is ignored, even though Rust parses it.
    #[test]
    fn a_signed_retry_is_ignored() {
        assert_eq!(Fields::of("retry: +5\ndata: x").retry, None);
        assert_eq!(Fields::of("retry: 5\ndata: x").retry, Some(5));
    }
}
