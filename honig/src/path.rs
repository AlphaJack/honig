//! Where a value failed to decode: the JSON pointer (`/attachments/0/url`) of the innermost value whose
//! decoding failed. A server answers which field is wrong; serde's own errors only say what.

use std::cell::RefCell;
use std::fmt;

use serde::de::{self, DeserializeSeed, Deserializer, Visitor};

/// Decodes `T` from `de`. On failure it also gives the pointer of the failing value (`""` for the root).
pub(crate) fn deserialize<'de, D, T>(de: D) -> Result<T, (String, D::Error)>
where
    D: Deserializer<'de>,
    T: de::Deserialize<'de>,
{
    NESTED.with_borrow_mut(|n| *n = None);
    let failed = RefCell::new(None);
    let tracked = Tracked { de, at: &Chain::Root, failed: &failed };
    T::deserialize(tracked).map_err(|e| (failed.into_inner().unwrap_or_default(), e))
}

/// The path to the value being decoded with the innermost last.
enum Chain<'a> {
    Root,
    Key(&'a Self, String),
    Index(&'a Self, usize),
}

impl Chain<'_> {
    /// Returns the key escaped as RFC 6901 says: `~` and `/` become `~0` and `~1`.
    fn pointer(&self) -> String {
        match self {
            Self::Root => String::new(),
            Self::Key(parent, k) => format!("{}/{}", parent.pointer(), k.replace('~', "~0").replace('/', "~1")),
            Self::Index(parent, i) => format!("{}/{i}", parent.pointer()),
        }
    }
}

thread_local! {
    /// Where a value decoded from its own text ([`crate::tagged::read_once`]) failed, relative to that value. The
    /// tracker around the value adds it to the value's own pointer.
    static NESTED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Records where a value decoded from its own text failed, relative to it: `/parcels/0/fragile`.
pub(crate) fn nested_failure(pointer: String) {
    NESTED.with_borrow_mut(|n| *n = Some(pointer));
}

/// Keeps the innermost failure. That is the first one recorded because errors propagate outwards. A value decoded from
/// its own text adds where inside it the decode failed.
fn record(failed: &RefCell<Option<String>>, at: &Chain<'_>) {
    let inside = NESTED.with_borrow_mut(Option::take).unwrap_or_default();
    let mut f = failed.borrow_mut();
    if f.is_none() {
        *f = Some(at.pointer() + &inside);
    }
}

/// Forgets where a value decoded from its own text failed, before a body is decoded without the tracker.
pub(crate) fn forget_nested() {
    NESTED.with_borrow_mut(|n| *n = None);
}

/// Where a decode of a body stopped.
pub(crate) struct Stop {
    /// How many bytes it read.
    pub(crate) read: usize,
    /// It failed for a value that is JSON, not for the JSON itself.
    pub(crate) in_value: bool,
    /// It failed because the body ended.
    pub(crate) ended: bool,
    /// `serde_json` stopped there, which checks every byte it reads. The probe of [`at`] decodes with it too.
    pub(crate) checked: bool,
}

/// Returns the pointer of the value that a decode of `body` failed in, from where it stopped. One pass over the bytes
/// read, without decoding them.
///
/// An error that a value raises after it was decoded gets its position only when the decoder is done with the object or
/// the list around it: past the `}` or the `]` that ends it, or past the `,` of a list. An error of that object or list
/// itself, or of the next item, has the same position. `fails_before_its_end` decodes `body` cut before that byte: when
/// it still fails for another reason than its end, the value failed, not what is around it.
pub(crate) fn at(body: &[u8], stop: &Stop, fails_before_its_end: impl FnOnce(&[u8]) -> bool) -> String {
    // Where a value decoded from its own text failed in the decode that stopped, before the probe decodes again.
    let nested = NESTED.with_borrow_mut(Option::take);
    let mut read = body.get(..stop.read).unwrap_or(body);
    if stop.in_value
        && let Some(end) = read.iter().rposition(|b| !b.is_ascii_whitespace())
        && let Some((before, b"}" | b"]" | b",")) =
            read.split_at_checked(end).map(|(before, rest)| (before, rest.trim_ascii()))
        && fails_before_its_end(before)
    {
        read = before;
    }
    // The last byte that a syntax error read is the one that JSON does not allow there.
    let refused = if stop.in_value || stop.ended { None } else { read.split_last() };
    let (mut frames, place, unfinished) = scan(refused.map_or(read, |(_, before)| before));
    // After a number or a literal that is whole, the error is about what follows it. A byte that continues the number
    // (`01`, `1.`, `1e`, `1e+`) makes it one that JSON does not allow.
    let in_number = |b: &u8| b.is_ascii_digit() || b".eE+-".contains(b);
    let in_scalar = unfinished
        || refused.is_some_and(|(byte, before)| {
            let run = before.iter().rev().take_while(|b| in_number(b)).count();
            let continues = match (byte, before.last()) {
                (b'0'..=b'9' | b'.' | b'e' | b'E', Some(last)) => last.is_ascii_digit(),
                (b'+' | b'-', Some(last)) => matches!(last, b'e' | b'E'),
                _ => false,
            };
            continues
                && before.get(before.len().saturating_sub(run)).is_some_and(|b| b.is_ascii_digit() || *b == b'-')
                && matches!(place, Place::Scalar)
        });
    let members = match place {
        // An error of a key that is not about the syntax is the object's: a member that it does not have.
        Place::Key => frames.len().saturating_sub(1),
        Place::AfterKey if stop.in_value => frames.len().saturating_sub(1),
        // What follows a value that decoded is not JSON, or is missing: the object fails, or the next item of the list.
        Place::Done | Place::Scalar if !stop.in_value && !in_scalar => {
            if let Some(Frame::Array(index)) = frames.last_mut() {
                *index += 1;
                frames.len()
            } else {
                frames.len().saturating_sub(1)
            }
        }
        Place::AfterKey | Place::Colon | Place::Value | Place::Done | Place::Scalar => frames.len(),
    };
    let mut pointer: String = frames.iter().take(members).map(Frame::token).collect();
    forget_nested();
    pointer.push_str(&nested.unwrap_or_default());
    pointer
}

/// Returns the objects and lists that `read` ends in, the outermost first, where it ends in the innermost, and whether
/// it ends in a number or a literal that is not whole.
fn scan(read: &[u8]) -> (Vec<Frame<'_>>, Place, bool) {
    let mut frames = vec![];
    let mut unfinished = false;
    let mut place = Place::Value;
    let mut i = 0;
    while let Some(&b) = read.get(i) {
        i += 1;
        match (b, place) {
            (b'"', Place::Key) => match string_end(read, i) {
                Some(end) => {
                    if let Some(Frame::Object(key)) = frames.last_mut() {
                        *key = read.get(i - 1..end);
                    }
                    (i, place) = (end, Place::AfterKey);
                }
                None => i = read.len(),
            },
            (b':', Place::AfterKey) => place = Place::Colon,
            (b'"', Place::Value | Place::Colon) => match string_end(read, i) {
                Some(end) => (i, place) = (end, Place::Scalar),
                None => i = read.len(),
            },
            (b'{', Place::Value | Place::Colon) => {
                frames.push(Frame::Object(None));
                place = Place::Key;
            }
            (b'[', Place::Value | Place::Colon) => {
                frames.push(Frame::Array(0));
                place = Place::Value;
            }
            (b'}', Place::Key | Place::Done | Place::Scalar) if matches!(frames.last(), Some(Frame::Object(_))) => {
                frames.pop();
                place = Place::Done;
            }
            // `]` closes a list that is empty or done, not one after a `,`.
            (b']', Place::Value) if matches!(frames.last(), Some(Frame::Array(0))) => {
                frames.pop();
                place = Place::Done;
            }
            (b']', Place::Done | Place::Scalar) if matches!(frames.last(), Some(Frame::Array(_))) => {
                frames.pop();
                place = Place::Done;
            }
            (b',', Place::Done | Place::Scalar) => match frames.last_mut() {
                Some(Frame::Object(key)) => {
                    *key = None;
                    place = Place::Key;
                }
                Some(Frame::Array(index)) => {
                    *index += 1;
                    place = Place::Value;
                }
                None => {}
            },
            // A number or a literal: it ends where a delimiter starts.
            (b'-' | b'0'..=b'9' | b'a'..=b'z', Place::Value | Place::Colon) => {
                let rest = read.get(i..).unwrap_or_default();
                let end = i + rest.iter().position(|c| b" \t\n\r,]}".contains(c)).unwrap_or(rest.len());
                let token = read.get(i - 1..end).unwrap_or_default();
                unfinished = end == read.len() && serde_json::from_slice::<de::IgnoredAny>(token).is_err();
                (i, place) = (end, Place::Scalar);
            }
            // Whitespace, or a byte that JSON does not allow there: the last byte read, where the decoder stopped.
            _ => {}
        }
    }
    (frames, place, unfinished)
}

/// Where the scan of [`at`] is in the innermost object or list.
#[derive(Clone, Copy)]
enum Place {
    /// Before a key or in it.
    Key,
    /// After a key, before its `:`.
    AfterKey,
    /// After the `:` of a key.
    Colon,
    /// Before a value or in it.
    Value,
    /// After an object or a list.
    Done,
    /// After a string, a number or a literal.
    Scalar,
}

/// An object with the text of its current key, quotes included, or a list with the index of its current item.
enum Frame<'a> {
    Object(Option<&'a [u8]>),
    Array(usize),
}

impl Frame<'_> {
    /// Returns the reference token of the current member: `/` and the key escaped as RFC 6901 says, or the index.
    fn token(&self) -> String {
        match self {
            Self::Object(Some(text)) => {
                let key = serde_json::from_slice::<String>(text)
                    .unwrap_or_else(|_| String::from_utf8_lossy(text).trim_matches('"').to_owned());
                format!("/{}", key.replace('~', "~0").replace('/', "~1"))
            }
            Self::Object(None) => String::new(),
            Self::Array(index) => format!("/{index}"),
        }
    }
}

/// Returns the index after the closing quote of the string whose text starts at `from`. `None`: `read` ends in it.
fn string_end(read: &[u8], mut from: usize) -> Option<usize> {
    while let Some(at) = read.get(from..).and_then(|rest| memchr::memchr2(b'"', b'\\', rest)) {
        if read.get(from + at) == Some(&b'"') {
            return Some(from + at + 1);
        }
        from += at + 2;
    }
    None
}

struct Tracked<'a, 'b, D> {
    de: D,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
}

/// Forwards each `deserialize_*` with the visitor wrapped. It records the path when it fails.
macro_rules! forward {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, D::Error> {
            let (at, failed) = (self.at, self.failed);
            let wrapped = Wrap { inner: visitor, at, failed };
            self.de.$method($($arg,)* wrapped).inspect_err(|_| record(failed, at))
        }
    )*};
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Tracked<'_, '_, D> {
    type Error = D::Error;

    every_deserializer!(forward);

    fn is_human_readable(&self) -> bool {
        self.de.is_human_readable()
    }
}

/// A visitor whose maps, sequences and nested values keep tracking.
/// `Visitor::expecting` of a visitor that wraps `inner`. That is what the wrapped visitor expects.
macro_rules! expecting {
    () => {
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.inner.expecting(f)
        }
    };
}

struct Wrap<'a, 'b, V> {
    inner: V,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Wrap<'_, '_, V> {
    type Value = V::Value;

    expecting!();

    forward_visits!(
        |this| this.inner;
        visit_bool(bool),
        visit_i8(i8),
        visit_i16(i16),
        visit_i32(i32),
        visit_i64(i64),
        visit_i128(i128),
        visit_u8(u8),
        visit_u16(u16),
        visit_u32(u32),
        visit_u64(u64),
        visit_u128(u128),
        visit_f32(f32),
        visit_f64(f64),
        visit_char(char),
        visit_str(&str),
        visit_borrowed_str(&'de str),
        visit_string(String),
        visit_bytes(&[u8]),
        visit_borrowed_bytes(&'de [u8]),
        visit_byte_buf(Vec<u8>),
    );

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        self.inner.visit_none()
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        self.inner.visit_unit()
    }

    fn visit_some<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
        self.inner.visit_some(Tracked { de, at: self.at, failed: self.failed })
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
        self.inner.visit_newtype_struct(Tracked { de, at: self.at, failed: self.failed })
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        self.inner.visit_seq(Seq { inner: seq, at: self.at, failed: self.failed, index: 0 })
    }

    fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        self.inner.visit_map(Map { inner: map, at: self.at, failed: self.failed, key: None })
    }

    fn visit_enum<A: de::EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
        self.inner.visit_enum(Enum { inner: data, at: self.at, failed: self.failed })
    }
}

/// A seed that decodes its value tracked at `at`.
struct Seed<'a, 'b, S> {
    inner: S,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Seed<'_, '_, S> {
    type Value = S::Value;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<S::Value, D::Error> {
        self.inner.deserialize(Tracked { de, at: self.at, failed: self.failed })
    }
}

struct Seq<'a, 'b, A> {
    inner: A,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
    index: usize,
}

impl<'de, A: de::SeqAccess<'de>> de::SeqAccess<'de> for Seq<'_, '_, A> {
    type Error = A::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, A::Error> {
        let at = Chain::Index(self.at, self.index);
        self.index += 1;
        let failed = self.failed;
        self.inner.next_element_seed(Seed { inner: seed, at: &at, failed }).inspect_err(|_| record(failed, &at))
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

struct Map<'a, 'b, A> {
    inner: A,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
    /// The key just decoded when it is text.
    key: Option<String>,
}

impl<'de, A: de::MapAccess<'de>> de::MapAccess<'de> for Map<'_, '_, A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, A::Error> {
        let mut key = None;
        let found = self.inner.next_key_seed(KeySeed { inner: seed, key: &mut key });
        self.key = key;
        found.inspect_err(|_| record(self.failed, self.at))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        let at = Chain::Key(self.at, self.key.take().unwrap_or_default());
        let failed = self.failed;
        self.inner.next_value_seed(Seed { inner: seed, at: &at, failed }).inspect_err(|_| record(failed, &at))
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

/// Reads a map key and keeps its text for the path.
struct KeySeed<'k, S> {
    inner: S,
    key: &'k mut Option<String>,
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for KeySeed<'_, S> {
    type Value = S::Value;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<S::Value, D::Error> {
        self.inner.deserialize(KeyDeserializer { de, key: self.key })
    }
}

/// A map key's deserializer: string keys are noted on their way to the visitor.
struct KeyDeserializer<'k, D> {
    de: D,
    key: &'k mut Option<String>,
}

macro_rules! key_forward {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, D::Error> {
            self.de.$method($($arg,)* KeyVisitor { inner: visitor, key: self.key })
        }
    )*};
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for KeyDeserializer<'_, D> {
    type Error = D::Error;

    every_deserializer!(key_forward);

    fn is_human_readable(&self) -> bool {
        self.de.is_human_readable()
    }
}

struct KeyVisitor<'k, V> {
    inner: V,
    key: &'k mut Option<String>,
}

/// Visitor methods that note their value as the key, then pass it on unchanged.
macro_rules! key_visit {
    ($($method:ident($ty:ty)),* $(,)?) => {$(
        fn $method<E: de::Error>(self, v: $ty) -> Result<Self::Value, E> {
            *self.key = Some(v.to_string());
            self.inner.$method(v)
        }
    )*};
}

impl<'de, V: Visitor<'de>> Visitor<'de> for KeyVisitor<'_, V> {
    type Value = V::Value;

    expecting!();

    key_visit!(visit_str(&str), visit_borrowed_str(&'de str), visit_string(String), visit_u64(u64), visit_i64(i64));
    forward_visits!(
        |this| this.inner;
        visit_bool(bool),
        visit_u8(u8),
        visit_u16(u16),
        visit_u32(u32),
        visit_i8(i8),
        visit_i16(i16),
        visit_i32(i32),
        visit_f64(f64),
        visit_bytes(&[u8]),
        visit_byte_buf(Vec<u8>),
    );

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        self.inner.visit_unit()
    }
}

struct Enum<'a, 'b, A> {
    inner: A,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
}

impl<'a, 'b, 'de, A: de::EnumAccess<'de>> de::EnumAccess<'de> for Enum<'a, 'b, A> {
    type Error = A::Error;
    type Variant = Variant<'a, 'b, A::Variant>;

    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Self::Variant), A::Error> {
        let (at, failed) = (self.at, self.failed);
        let (value, variant) = self.inner.variant_seed(seed).inspect_err(|_| record(failed, at))?;
        Ok((value, Variant { inner: variant, at, failed }))
    }
}

struct Variant<'a, 'b, A> {
    inner: A,
    at: &'a Chain<'a>,
    failed: &'b RefCell<Option<String>>,
}

impl<'de, A: de::VariantAccess<'de>> de::VariantAccess<'de> for Variant<'_, '_, A> {
    type Error = A::Error;

    fn unit_variant(self) -> Result<(), A::Error> {
        self.inner.unit_variant()
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, A::Error> {
        self.inner.newtype_variant_seed(Seed { inner: seed, at: self.at, failed: self.failed })
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, A::Error> {
        self.inner.tuple_variant(len, Wrap { inner: visitor, at: self.at, failed: self.failed })
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, A::Error> {
        self.inner.struct_variant(fields, Wrap { inner: visitor, at: self.at, failed: self.failed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, serde::Deserialize)]
    #[expect(dead_code, reason = "only decoding is tested")]
    struct Payload {
        body: Option<String>,
        attachments: Option<Vec<Attachment>>,
    }

    #[derive(Debug, serde::Deserialize)]
    #[expect(dead_code, reason = "only decoding is tested")]
    struct Attachment {
        url: String,
    }

    fn pointer(json: &str) -> String {
        let mut de = serde_json::Deserializer::from_str(json);
        deserialize::<_, Payload>(&mut de).err().map_or_else(|| "ok".to_owned(), |(p, _)| p)
    }

    #[test]
    fn points_at_the_failing_value() {
        assert_eq!(pointer(r#"{"body": "hi"}"#), "ok");
        assert_eq!(pointer(r#"{"body": 5}"#), "/body");
        assert_eq!(pointer(r#"{"attachments": [{"url": "a"}, {"url": 3}]}"#), "/attachments/1/url");
        assert_eq!(pointer(r#"{"attachments": [{}]}"#), "/attachments/0");
        // A struct decoded from a sequence: its first field is element 0.
        assert_eq!(pointer("[1]"), "/0");
        assert_eq!(pointer("5"), "");
    }
}
