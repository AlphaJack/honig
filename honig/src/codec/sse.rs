//! Server-Sent Events (`text/event-stream`).

use std::borrow::Cow;
use std::fmt;

use serde::de::{self, DeserializeOwned, Deserializer, Visitor};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::error::to_value;
use crate::text::{DecodeError, DecodeSide};
use crate::{ClientError, value::convert::Convert};

/// Returns Server-Sent Events. The fields of each item (`event`, `data`, `id`, `retry`, ...) become SSE fields.
/// Non-string values are written as JSON.
pub fn sse_encode<T: Serialize>(items: &[T]) -> Result<Vec<u8>, ClientError> {
    let mut out = vec![];
    for i in items {
        sse_write(&mut out, i)?;
    }
    Ok(out)
}

/// Appends one item to `out` as an event. A stream writes each item into the piece that it sends: no buffer per item.
pub(crate) fn sse_write<T: Serialize>(out: &mut Vec<u8>, item: &T) -> Result<(), ClientError> {
    // A struct decides by the fields that it declares. The fields that this
    // value sets do not count. `{id, data}` with `id: None` is still an event.
    // So `sse_item` decodes it back the same way. Other values decide by their keys.
    let declared = struct_shape(item);
    // A struct that is not an event is its data. It is written as JSON straight: through a `Value` each item
    // would be a map, and its keys would come out sorted and not in the order that JSON Lines writes them.
    if declared.is_some_and(|d| !d.is_event()) {
        out.extend_from_slice(b"data: ");
        crate::value::json::to_writer(out, item, true).map_err(ClientError::Encode)?;
        out.extend_from_slice(b"\n\n");
        return Ok(());
    }
    if declared.is_some_and(Shape::is_event) {
        item.serialize(EventFields(out)).map_err(|e| ClientError::Encode(e.to_string()))?;
        out.push(b'\n');
        return Ok(());
    }
    match to_value(item)? {
        // An item shaped like an event is written field by field. It has only
        // `data`, `event`, `id` and `retry` (3.2 section 4.14.5). Any other item
        // is the data of the event as JSON. Every `text/event-stream` parser
        // ignores other field names. `EventSource` does too.
        Value::Object(o) if declared.is_none() && o.keys().all(|k| is_event_key(k)) => {
            for (k, v) in o {
                let text = match v {
                    Value::Null => continue,
                    Value::String(s) => s,
                    other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
                        other.to_string()
                    }
                };
                push_field(out, &k, &text)?;
            }
        }
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_)) => {
            push_text(out, &["data: ", &other.to_string(), "\n"]);
        }
    }
    out.push(b'\n');
    Ok(())
}

/// Appends each piece of text.
pub(crate) fn push_text(out: &mut Vec<u8>, pieces: &[&str]) {
    for p in pieces {
        out.extend_from_slice(p.as_bytes());
    }
}

/// Writes one field. A `data` value goes line by line. Any other value goes on its one line.
/// Errors: an `id` or `event` with a line break or an `id` with a NUL. No parser parses these back as written.
pub(crate) fn push_field(out: &mut Vec<u8>, key: &str, value: &str) -> Result<(), ClientError> {
    if key != "data" && (value.contains(['\r', '\n']) || (key == "id" && value.contains('\0'))) {
        return Err(ClientError::Encode(format!("an event's `{key}` cannot contain a line break or a NUL: {value:?}")));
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

/// Decodes a `text/event-stream` body into one item per event. The body may end inside an event with no blank line
/// after it. That event is dropped as WHATWG says. The stream broke off before it was whole.
pub fn sse_decode<T: DeserializeOwned, S: DecodeSide>(side: S, body: &[u8]) -> Result<Vec<T>, S::Error> {
    let body = body.strip_prefix("\u{feff}".as_bytes()).unwrap_or(body);
    let mut items = vec![];
    let mut rest = body;
    while let Ok((block, consumed)) = sse_boundary(rest, 0, true) {
        let text = sse_text(rest.get(..block).unwrap_or_default());
        let fields = Fields::of(&text);
        // A block without `data` dispatches no event: only comments, or only `id`, `event` or `retry`.
        if fields.data.is_some() {
            items.push(sse_item_of(side, &text, fields)?);
        }
        rest = rest.get(consumed..).unwrap_or_default();
    }
    Ok(items)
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

/// Returns one event of a `text/event-stream` body parsed as WHATWG says (3.2 section 4.14.5), with its [`Fields`].
pub(crate) fn sse_item<T: DeserializeOwned, S: DecodeSide>(side: S, block: &str) -> Result<T, S::Error> {
    sse_item_of(side, block, Fields::of(block))
}

/// Returns one event of `block` as [`sse_item`] does, from its `fields` already parsed.
pub(crate) fn sse_item_of<T: DeserializeOwned, S: DecodeSide>(
    side: S,
    block: &str,
    fields: Fields<'_>,
) -> Result<T, S::Error> {
    // The mirror of `sse_encode`. A struct whose fields are all event fields was
    // written field by field. Its `data` is never a whole item even when it
    // contains a JSON object. Any other struct was written whole as JSON in `data`.
    // Without a declared field list a `data` that contains a JSON object with keys
    // other than the event fields is a whole item.
    let asked = asked_by::<T>();
    let event_shaped = matches!(asked, Asked::Struct(fields) if is_event_shape(fields));
    let data = fields.data.as_deref();
    // A declared struct decodes its JSON text straight. Through a `Value` every key and string would be
    // allocated twice.
    // The error of a declared struct whose JSON text did not decode: it names the field that is wrong, where the
    // fields of the event would only miss the declared ones. The fields are never a scalar.
    let mut whole = None;
    let is_whole = |d: &&str| match asked {
        Asked::Struct(_) => !event_shaped && d.trim_start().starts_with('{'),
        Asked::Scalar => true,
        Asked::Other => false,
    };
    if let Some(d) = data.filter(is_whole) {
        match crate::value::json::from_str::<T>(d) {
            Ok(item) => return Ok(item),
            Err(e) => whole = Some(e),
        }
    }
    if matches!(asked, Asked::Other)
        && let Some(d) = data
        && has_item_key(d)
        && let Ok(item) = crate::value::json::from_str::<T>(d)
    {
        return Ok(item);
    }
    match T::deserialize(Convert(Value::Object(fields.into_map()))) {
        Ok(item) => Ok(item),
        // Items that are not objects travel as `data: <json>`.
        Err(e) => {
            let data = sse_data(block);
            if whole.is_none()
                && let Some(item) = data.as_deref().and_then(|d| crate::value::json::from_str::<T>(d).ok())
            {
                return Ok(item);
            }
            // An item written whole whose `data` is no JSON at all. An example is `[DONE]`, the end marker that some
            // APIs send. Say so and not which field the fields of the event lacked.
            match data.filter(|d| !event_shaped && crate::value::json::from_str::<de::IgnoredAny>(d).is_err()) {
                Some(d) => {
                    Err(side
                        .fail(DecodeError::malformed(block.as_bytes(), format!("the event's data is not JSON: `{d}`"))))
                }
                None => match whole {
                    Some(whole) => Err(side.fail(DecodeError::invalid(block.as_bytes(), whole))),
                    None => Err(side.fail(DecodeError::invalid(block.as_bytes(), e))),
                },
            }
        }
    }
}

/// The fields of one event: `data` lines join with `\n`, the last `event` and `id` win, and `retry` is a number only when
/// all digits. Other fields and comments are ignored.
#[derive(Default, Clone)]
pub(crate) struct Fields<'a> {
    pub(crate) data: Option<Cow<'a, str>>,
    event: Option<&'a str>,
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

    /// Returns the fields as an object for a struct of event fields.
    fn into_map(self) -> Map<String, Value> {
        let mut o = Map::new();
        let texts = [
            ("data", self.data.map(Cow::into_owned)),
            ("event", self.event.map(str::to_owned)),
            ("id", self.id.map(str::to_owned)),
        ];
        for (key, text) in texts {
            if let Some(text) = text {
                o.insert(key.to_owned(), Value::String(text));
            }
        }
        if let Some(n) = self.retry {
            o.insert("retry".to_owned(), Value::from(n));
        }
        o
    }
}

/// Returns the `data` of an event block with its lines joined with `\n`. This is what [`sse_item`] decoded. The rare
/// item that needs it again uses it.
fn sse_data(block: &str) -> Option<String> {
    let lines: Vec<&str> = sse_lines(block)
        .map(|l| l.split_once(':').unwrap_or((l, "")))
        .filter(|(k, _)| *k == "data")
        .map(|(_, v)| v.strip_prefix(' ').unwrap_or(v))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Returns a field that `text/event-stream` defines. Every parser ignores other names. `EventSource` does too.
fn is_event_key(key: &str) -> bool {
    matches!(key, "data" | "event" | "id" | "retry")
}

/// Whether `text` is a JSON object with a key that is no field of an event: then it is a whole item. Its first key
/// alone usually tells, with no pass over the values. The decoder of the item checks the rest.
fn has_item_key(text: &str) -> bool {
    first_key(text).is_some_and(|key| !is_event_key(key))
        || crate::value::json::from_str::<ItemKeys>(text).is_ok_and(|keys| keys.0)
}

/// Returns the first key of the JSON object `text`. `None` when it is no object, has no key or the key has an escape.
fn first_key(text: &str) -> Option<&str> {
    let (key, _) = text.trim_start().strip_prefix('{')?.trim_start().strip_prefix('"')?.split_once('"')?;
    (!key.contains('\\')).then_some(key)
}

/// Whether a JSON object has a key that is no field of an event: then it is a whole item. Its values are skipped.
struct ItemKeys(bool);

impl<'de> de::Deserialize<'de> for ItemKeys {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ItemKeys;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<ItemKeys, A::Error> {
                let mut item = false;
                while let Some(crate::value::tagged::Key(key)) = map.next_key()? {
                    item |= !is_event_key(&key);
                    map.next_value::<de::IgnoredAny>()?;
                }
                Ok(ItemKeys(item))
            }
        }
        d.deserialize_map(V)
    }
}

/// Returns an item type that describes the event itself. It declares fields and all of them are event fields.
fn is_event_shape(fields: &[&str]) -> bool {
    !fields.is_empty() && fields.iter().all(|k| is_event_key(k))
}

/// Returns the shape of the fields that a struct declares from its `Serialize`, set or skipped. `None`
/// for anything else such as a map, a scalar or a struct with flattened fields.
fn struct_shape<T: Serialize + ?Sized>(v: &T) -> Option<Shape> {
    v.serialize(FieldNames).ok()
}

/// What the `Deserialize` of a type asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    /// A struct of these fields.
    Struct(&'static [&'static str]),
    /// A boolean, a number or a string.
    Scalar,
    Other,
}

/// Returns what the `Deserialize` of `T` asks for.
fn asked_by<T: DeserializeOwned>() -> Asked {
    match T::deserialize(FieldNames) {
        Err(FieldsError(asked)) => asked,
        Ok(_) => Asked::Other,
    }
}

/// Reads the field names of a struct through serde without its values.
struct FieldNames;

/// Not a struct. Or (as a deserializer) what a type asked for.
#[derive(Debug)]
struct FieldsError(Asked);

impl fmt::Display for FieldsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a struct")
    }
}
impl std::error::Error for FieldsError {}
impl serde::ser::Error for FieldsError {
    fn custom<M: fmt::Display>(_: M) -> Self {
        Self(Asked::Other)
    }
}
impl de::Error for FieldsError {
    fn custom<M: fmt::Display>(_: M) -> Self {
        Self(Asked::Other)
    }
}

/// Answers that a type asks for a scalar.
macro_rules! asks_scalar {
    ($($f:ident)*) => {
        $(fn $f<V: Visitor<'de>>(self, _: V) -> Result<V::Value, FieldsError> { Err(FieldsError(Asked::Scalar)) })*
    };
}

impl<'de> Deserializer<'de> for FieldNames {
    type Error = FieldsError;

    asks_scalar! {
        deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_i128
        deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128 deserialize_f32
        deserialize_f64 deserialize_char deserialize_str deserialize_string
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, FieldsError> {
        Err(FieldsError(Asked::Other))
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, FieldsError> {
        Err(FieldsError(Asked::Struct(fields)))
    }

    serde::forward_to_deserialize_any! {
        bytes byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

/// Collects the keys a struct encodes or skips.
struct FieldList(Shape);

/// How many fields a struct declares and how many of them are event fields. Counted, not collected: a stream asks
/// for each item.
#[derive(Clone, Copy, Default)]
struct Shape {
    fields: usize,
    event_fields: usize,
}

impl Shape {
    /// Returns whether the struct declares fields and all of them are event fields.
    const fn is_event(self) -> bool {
        self.fields > 0 && self.fields == self.event_fields
    }
}

impl serde::ser::SerializeStruct for FieldList {
    type Ok = Shape;
    type Error = FieldsError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, _: &T) -> Result<(), FieldsError> {
        self.skip_field(key)
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), FieldsError> {
        self.0.fields += 1;
        self.0.event_fields += usize::from(is_event_key(key));
        Ok(())
    }
    fn end(self) -> Result<Shape, FieldsError> {
        Ok(self.0)
    }
}

impl Serializer for FieldNames {
    type Ok = Shape;
    type Error = FieldsError;
    type SerializeSeq = serde::ser::Impossible<Shape, FieldsError>;
    type SerializeTuple = serde::ser::Impossible<Shape, FieldsError>;
    type SerializeTupleStruct = serde::ser::Impossible<Shape, FieldsError>;
    type SerializeTupleVariant = serde::ser::Impossible<Shape, FieldsError>;
    type SerializeMap = serde::ser::Impossible<Shape, FieldsError>;
    type SerializeStruct = FieldList;
    type SerializeStructVariant = serde::ser::Impossible<Shape, FieldsError>;

    // Every non-struct shape: no field list.
    scalar_serializers!(refuse!(Shape, FieldsError, FieldsError(Asked::Other);));
    empty_serializers!(refuse!(Shape, FieldsError, FieldsError(Asked::Other);));
    refuse!(Shape, FieldsError, FieldsError(Asked::Other); serialize_f32(v: f32), serialize_f64(v: f64));

    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<Shape, FieldsError> {
        Err(FieldsError(Asked::Other))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, _: &T) -> Result<Shape, FieldsError> {
        Err(FieldsError(Asked::Other))
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Shape, FieldsError> {
        Err(FieldsError(Asked::Other))
    }
    refuse_compound!(FieldsError(Asked::Other); seq tuple tuple_struct tuple_variant map struct_variant);
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<FieldList, FieldsError> {
        Ok(FieldList(Shape::default()))
    }
}

/// Writes a struct of event fields field by field: a string as it is, a field that is `None` not at all, and any
/// other value as JSON.
struct EventFields<'a>(&'a mut Vec<u8>);

/// A field that does not encode, or ([`FieldText`]) a value that is no text.
#[derive(Debug)]
enum EncodeError {
    NotText,
    Failed(String),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotText => f.write_str("a value that is no text"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for EncodeError {}
impl serde::ser::Error for EncodeError {
    fn custom<M: fmt::Display>(m: M) -> Self {
        Self::Failed(m.to_string())
    }
}

/// The error of an item that [`struct_shape`] found to be a struct and that then writes itself as something else.
fn no_struct() -> EncodeError {
    EncodeError::Failed("an item of event fields is no struct".to_owned())
}

impl serde::ser::SerializeStruct for EventFields<'_> {
    type Ok = ();
    type Error = EncodeError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), EncodeError> {
        match v.serialize(FieldText { out: self.0, key }) {
            Err(EncodeError::NotText) => {}
            written => return written,
        }
        // JSON text has no line break: it is one line, and an `id` or `event` of it needs no check.
        push_text(self.0, &[key, ": "]);
        crate::value::json::to_writer(self.0, v, true).map_err(EncodeError::Failed)?;
        self.0.push(b'\n');
        Ok(())
    }
    fn end(self) -> Result<(), EncodeError> {
        Ok(())
    }
}

impl Serializer for EventFields<'_> {
    type Ok = ();
    type Error = EncodeError;
    type SerializeSeq = serde::ser::Impossible<(), EncodeError>;
    type SerializeTuple = serde::ser::Impossible<(), EncodeError>;
    type SerializeTupleStruct = serde::ser::Impossible<(), EncodeError>;
    type SerializeTupleVariant = serde::ser::Impossible<(), EncodeError>;
    type SerializeMap = serde::ser::Impossible<(), EncodeError>;
    type SerializeStruct = Self;
    type SerializeStructVariant = serde::ser::Impossible<(), EncodeError>;

    scalar_serializers!(refuse!((), EncodeError, no_struct();));
    empty_serializers!(refuse!((), EncodeError, no_struct();));
    refuse!((), EncodeError, no_struct(); serialize_f32(v: f32), serialize_f64(v: f64));

    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<(), EncodeError> {
        Err(no_struct())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, _: &T) -> Result<(), EncodeError> {
        Err(no_struct())
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), EncodeError> {
        Err(no_struct())
    }
    refuse_compound!(no_struct(); seq tuple tuple_struct tuple_variant map struct_variant);
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self, EncodeError> {
        Ok(self)
    }
}

/// Writes one event field whose value is a string, or skips one that is `None`. Any other value is
/// [`EncodeError::NotText`]: it is written as JSON.
struct FieldText<'a> {
    out: &'a mut Vec<u8>,
    key: &'static str,
}

impl Serializer for FieldText<'_> {
    type Ok = ();
    type Error = EncodeError;
    type SerializeSeq = serde::ser::Impossible<(), EncodeError>;
    type SerializeTuple = serde::ser::Impossible<(), EncodeError>;
    type SerializeTupleStruct = serde::ser::Impossible<(), EncodeError>;
    type SerializeTupleVariant = serde::ser::Impossible<(), EncodeError>;
    type SerializeMap = serde::ser::Impossible<(), EncodeError>;
    type SerializeStruct = serde::ser::Impossible<(), EncodeError>;
    type SerializeStructVariant = serde::ser::Impossible<(), EncodeError>;

    refuse!((), EncodeError, EncodeError::NotText;
        serialize_bool(v: bool), serialize_i8(v: i8), serialize_i16(v: i16), serialize_i32(v: i32),
        serialize_i64(v: i64), serialize_i128(v: i128), serialize_u8(v: u8), serialize_u16(v: u16),
        serialize_u32(v: u32), serialize_u64(v: u64), serialize_u128(v: u128), serialize_f32(v: f32),
        serialize_f64(v: f64), serialize_bytes(v: &[u8]), serialize_unit_struct(name: &'static str),
    );
    refuse_compound!(EncodeError::NotText; seq tuple tuple_struct tuple_variant map struct struct_variant);

    fn serialize_str(self, v: &str) -> Result<(), EncodeError> {
        push_field(self.out, self.key, v).map_err(|e| EncodeError::Failed(e.to_string()))
    }
    fn serialize_char(self, v: char) -> Result<(), EncodeError> {
        self.serialize_str(&v.to_string())
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), EncodeError> {
        self.serialize_str(variant)
    }
    fn serialize_none(self) -> Result<(), EncodeError> {
        Ok(())
    }
    fn serialize_unit(self) -> Result<(), EncodeError> {
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<(), EncodeError> {
        v.serialize(self)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<(), EncodeError> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), EncodeError> {
        Err(EncodeError::NotText)
    }
}

#[cfg(test)]
mod tests {
    use assert_matches::assert_matches;

    use super::*;

    /// A struct that is not an event is its JSON as `data`, with its fields in the order that it declares them.
    #[test]
    fn a_struct_that_is_not_an_event_keeps_its_field_order() {
        #[derive(serde::Serialize)]
        struct Tile {
            tile: &'static str,
            rows: i64,
        }
        let body = sse_encode(&[Tile { tile: "a", rows: 1 }, Tile { tile: "b\nc", rows: 2 }]).unwrap();
        assert_eq!(
            String::from_utf8(body).unwrap(),
            "data: {\"tile\":\"a\",\"rows\":1}\n\ndata: {\"tile\":\"b\\nc\",\"rows\":2}\n\n"
        );
    }

    /// A struct of event fields is written field by field: a string or a unit variant as it is, a field that is `None`
    /// not at all, any other value as JSON on one line. An `id` with a line break is an error.
    #[test]
    fn a_struct_of_event_fields_writes_each_field() {
        #[derive(serde::Serialize)]
        enum Kind {
            #[serde(rename = "restock")]
            Restock,
        }
        #[derive(serde::Serialize)]
        struct Stock {
            sku: &'static str,
            count: u32,
        }
        #[derive(serde::Serialize)]
        struct Update {
            id: Option<&'static str>,
            event: Kind,
            data: Stock,
            retry: u64,
        }
        let update = Update { id: None, event: Kind::Restock, data: Stock { sku: "a\nb", count: 2 }, retry: 5 };
        let body = String::from_utf8(sse_encode(&[update]).unwrap()).unwrap();
        assert_eq!(body, "event: restock\ndata: {\"sku\":\"a\\nb\",\"count\":2}\nretry: 5\n\n");
        let broken = Update { id: Some("a\nb"), event: Kind::Restock, data: Stock { sku: "", count: 0 }, retry: 0 };
        assert_matches!(sse_encode(&[broken]), Err(ClientError::Encode(_)));
    }

    /// A struct whose JSON has a field of the wrong type gets the error of that field, not of the fields of the event.
    #[test]
    fn an_item_with_a_field_of_the_wrong_type_names_the_field() {
        #[derive(Debug, serde::Deserialize)]
        #[expect(dead_code, reason = "only decoded")]
        struct Stock {
            name: String,
            stock: u32,
        }
        let body = b"data: {\"name\":\"x\",\"stock\":\"two\"}\n\n";
        let err = sse_decode::<Stock, _>(Some(200), body).unwrap_err();
        assert!(err.to_string().contains("expected u32"), "{err}");
    }

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Frame {
        data: String,
        event: Option<String>,
        id: Option<String>,
        retry: Option<u64>,
    }

    fn events(body: &str) -> Vec<Frame> {
        sse_decode(Some(200), body.as_bytes()).expect("decodes")
    }

    #[test]
    fn every_line_ending_separates_events() {
        for body in [
            "data: a\n\ndata: b\n\n",
            "data: a\r\n\r\ndata: b\r\n\r\n",
            "data: a\r\rdata: b\r\r",
            "data: a\n\r\ndata: b\n\r",
        ] {
            let got: Vec<String> = events(body).into_iter().map(|e| e.data).collect();
            assert_eq!(got, ["a", "b"], "{body:?}");
        }
    }

    #[test]
    fn data_lines_join_and_other_fields_take_the_last_value() {
        let e = events("event: x\nevent: y\ndata: 1\ndata: 2\nid: 7\nretry: 3000\nfoo: bar\n\n");
        assert_eq!(
            e,
            [Frame { data: "1\n2".into(), event: Some("y".into()), id: Some("7".into()), retry: Some(3000) }]
        );
    }

    #[test]
    fn a_block_without_data_dispatches_nothing() {
        let e = events(": heartbeat\n\nid: 5\n\nevent: ping\n\ndata: x\n\n");
        assert_eq!(e.len(), 1, "only the block with data");
        assert_eq!(e[0].data, "x");
    }

    #[test]
    fn an_event_the_body_ends_inside_is_dropped() {
        let got: Vec<String> = events("data: a\n\ndata: b\n").into_iter().map(|e| e.data).collect();
        assert_eq!(got, ["a"]);
    }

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
    fn data_splits_at_every_line_ending_and_other_fields_refuse_one() {
        let e = serde_json::json!({"data": "a\r\nb\rc\n\nd"});
        let body = sse_encode(&[e]).unwrap();
        assert_eq!(String::from_utf8_lossy(&body), "data: a\ndata: b\ndata: c\ndata: \ndata: d\n\n");
        assert_eq!(events(&String::from_utf8_lossy(&body))[0].data, "a\nb\nc\n\nd");
        for invalid in
            [serde_json::json!({"data": "x", "id": "a\rb"}), serde_json::json!({"data": "x", "event": "a\nb"})]
        {
            assert_matches!(sse_encode(&[invalid]), Err(ClientError::Encode(_)));
        }
        assert_matches!(sse_encode(&[serde_json::json!({"data": "x", "id": "a\0"})]), Err(ClientError::Encode(_)));
    }

    #[test]
    fn a_non_numeric_retry_is_ignored_and_a_bom_is_skipped() {
        let e = events("\u{feff}data: x\nretry: 10s\n\n");
        assert_eq!(e, [Frame { data: "x".into(), event: None, id: None, retry: None }]);
        assert_eq!(events("data: x\nretry:\n\n")[0].retry, None, "empty");
    }

    #[test]
    fn an_item_that_is_not_an_event_travels_as_json_data() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Product {
            name: String,
            stock: u32,
        }
        let p = Product { name: "x".into(), stock: 2 };
        let body = sse_encode(std::slice::from_ref(&p)).unwrap();
        let text = String::from_utf8(body.clone()).unwrap();
        let json = text.strip_prefix("data: ").and_then(|t| t.strip_suffix("\n\n")).expect("one data line");
        assert_eq!(serde_json::from_str::<Value>(json).unwrap(), serde_json::json!({"name": "x", "stock": 2}));
        assert_eq!(sse_decode::<Product, _>(Some(200), &body).unwrap(), [p]);
        let e = serde_json::json!({"data": "hi", "event": "greet"});
        assert_eq!(String::from_utf8(sse_encode(&[e]).unwrap()).unwrap(), "data: hi\nevent: greet\n\n");
    }

    /// The learn.openapis.org Sequential Media Types example: `itemSchema` with
    /// `id` and an object `data`.
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Update {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<Map<String, Value>>,
    }

    #[test]
    fn an_event_shaped_item_with_object_data_round_trips() {
        let data = serde_json::json!({"k": "v"}).as_object().cloned();
        for u in [Update { id: Some("s".into()), data: data.clone() }, Update { id: None, data }] {
            let body = sse_encode(std::slice::from_ref(&u)).unwrap();
            assert_eq!(sse_decode::<Update, _>(Some(200), &body).unwrap(), [u], "{}", String::from_utf8_lossy(&body));
        }
    }

    #[test]
    fn a_struct_decides_by_its_declared_fields_not_by_the_ones_it_sets() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Tagged {
            #[serde(skip_serializing_if = "Option::is_none")]
            data: Option<Map<String, Value>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            kind: Option<String>,
        }
        // Only `data` is set but `kind` is declared. So the whole item travels as JSON.
        let t = Tagged { data: serde_json::json!({"k": "v"}).as_object().cloned(), kind: None };
        let body = sse_encode(std::slice::from_ref(&t)).unwrap();
        assert_eq!(String::from_utf8_lossy(&body), "data: {\"data\":{\"k\":\"v\"}}\n\n");
        assert_eq!(sse_decode::<Tagged, _>(Some(200), &body).unwrap(), [t]);
        assert_eq!(asked_by::<Update>(), Asked::Struct(&["id", "data"]));
        assert_eq!(asked_by::<Value>(), Asked::Other);
    }

    #[test]
    fn a_trailing_cr_waits_for_its_lf_while_streaming() {
        assert_eq!(sse_boundary(b"data: a\n\r", 0, false), Err(7), "may be \\r\\n");
        assert_eq!(sse_boundary(b"data: a\n\r", 0, true), Ok((7, 9)));
        assert_eq!(sse_boundary(b"data: a\n\r\nx", 0, false), Ok((7, 10)));
    }

    /// An event-shaped item decodes its `data` as the field. A `data` object is not the whole item.
    #[test]
    fn an_event_shaped_item_keeps_object_data_whole() {
        let inner = serde_json::json!({"data": {"k": "v"}}).as_object().cloned();
        let body = b"data: {\"data\": {\"k\": \"v\"}}\n\n";
        assert_eq!(sse_decode::<Update, _>(Some(200), body).unwrap(), [Update { id: None, data: inner }]);
    }

    #[test]
    fn an_id_with_nul_is_ignored_and_an_option_is_its_value() {
        let items = sse_decode::<Update, _>(Some(200), b"id: a\0b\ndata: {}\n\n").unwrap();
        assert_eq!(items[0].id, None);
        assert_eq!(String::from_utf8(sse_encode(&[Some(5)]).unwrap()).unwrap(), "data: 5\n\n");
    }

    fn text<T: Serialize>(item: T) -> String {
        String::from_utf8(sse_encode(&[item]).unwrap()).unwrap()
    }

    /// A map with a key that is no event field is the data of its event. A struct without fields is too.
    #[test]
    fn only_event_fields_are_written_field_by_field() {
        #[derive(Serialize)]
        struct Empty {}
        assert_eq!(text(serde_json::json!({"name": "x"})), "data: {\"name\":\"x\"}\n\n");
        assert_eq!(text(serde_json::json!({"data": "x"})), "data: x\n\n");
        assert_eq!(text(Empty {}), "data: {}\n\n");
    }

    /// An event inside an `Option`, a newtype or a newtype variant is written as the event it holds.
    #[test]
    fn a_wrapped_event_is_still_an_event() {
        #[derive(Serialize)]
        struct Ping {
            data: &'static str,
        }
        #[derive(Serialize)]
        struct Wrapped(Ping);
        #[derive(Serialize)]
        enum Named {
            #[serde(rename = "data")]
            Data(&'static str),
        }
        assert_eq!(text(Some(Ping { data: "a" })), "data: a\n\n");
        assert_eq!(text(Wrapped(Ping { data: "a" })), "data: a\n\n");
        assert_eq!(text(Named::Data("a")), "data: a\n\n");
    }

    /// Without a declared struct, `data` that holds an object with other keys than the event fields is the item.
    #[test]
    fn an_object_in_data_is_an_undeclared_item() {
        let items = sse_decode::<Value, _>(Some(200), b"data: {\"name\":\"a\"}\n\n").unwrap();
        assert_eq!(items, [serde_json::json!({"name": "a"})]);
    }

    /// An event key first, an object cut short and text that is no object.
    #[test]
    fn a_whole_item_has_a_key_that_is_no_event_field() {
        assert!(has_item_key("{\"data\":{\"sku\":1},\"name\":\"a\"}"));
        assert!(!has_item_key("{\"data\":{\"sku\":1},\"id\":\"a\"}"));
        assert!(has_item_key("{ \"a\\\"b\": 1}") && !has_item_key("{\"d\\u0061ta\": 1}"), "an escaped key");
        assert!(!has_item_key("[1]") && !has_item_key("{}") && !has_item_key("[DONE]"));
        let items = sse_decode::<Value, _>(Some(200), b"data: {\"name\":\"a\"\n\n").unwrap();
        assert_eq!(items, [serde_json::json!({"data": "{\"name\":\"a\""})]);
    }

    /// A `retry` with a sign is not all digits and is ignored, even though Rust parses it.
    #[test]
    fn a_signed_retry_is_ignored() {
        assert_eq!(Fields::of("retry: +5\ndata: x").retry, None);
        assert_eq!(Fields::of("retry: 5\ndata: x").retry, Some(5));
    }
}
