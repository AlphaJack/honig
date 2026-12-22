//! Canonical JSON: the same text for values that JSON Schema calls equal (2020-12 core 4.2.2). Object keys are
//! sorted and a number is written by its value. `uniqueItems`, `const` and `enum` compare by it.
//!
//! A fingerprint of a value for `uniqueItems` is the hash of that text, taken as the value serializes and without a
//! `serde_json::Value`. Each member of an object is hashed alone, and the object is the count and the sorted hashes of
//! its members: equal for any order of the members.

use std::cell::RefCell;
use std::fmt;

use serde::Serialize;
use serde::ser::{self, Impossible};
use serde_json::Value;

use crate::value::newtype::RAW_VALUE;
use crate::value::tagged::Content;

/// Returns the canonical JSON of `v`.
pub(crate) fn text(v: &Value) -> String {
    let mut out = String::new();
    canonical(v, &mut out);
    out
}

/// Returns the canonical JSON of a buffered value, as [`text`] does.
pub(crate) fn content_text(v: &Content<'_>) -> String {
    let mut out = String::new();
    canonical_content(v, &mut out);
    out
}

/// Where canonical JSON goes: a `String`, or a hash that never stores it.
trait Sink {
    fn text(&mut self, s: &str);
}

impl Sink for String {
    fn text(&mut self, s: &str) {
        self.push_str(s);
    }
}

/// Two hashes of the text written, each keyed apart: a false duplicate is as likely as a 128-bit collision.
struct Fingerprint(std::hash::DefaultHasher, std::hash::DefaultHasher);

impl Fingerprint {
    fn new() -> Self {
        let mut halves = Self(std::hash::DefaultHasher::new(), std::hash::DefaultHasher::new());
        std::hash::Hasher::write_u8(&mut halves.1, 1);
        halves
    }

    /// Adds a fingerprint already taken, such as that of a member of an object.
    fn hash(&mut self, h: u128) {
        std::hash::Hasher::write_u128(&mut self.0, h);
        std::hash::Hasher::write_u128(&mut self.1, h);
    }

    fn finish(&self) -> u128 {
        let half = |h: &std::hash::DefaultHasher| u128::from(std::hash::Hasher::finish(h));
        half(&self.0) << u64::BITS | half(&self.1)
    }
}

impl Sink for Fingerprint {
    fn text(&mut self, s: &str) {
        std::hash::Hasher::write(&mut self.0, s.as_bytes());
        std::hash::Hasher::write(&mut self.1, s.as_bytes());
    }
}

/// Lets `write!` reach a [`Sink`].
struct Formatted<'a, S: ?Sized>(&'a mut S);

impl<S: Sink + ?Sized> fmt::Write for Formatted<'_, S> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.text(s);
        Ok(())
    }
}

/// Writes `args` to `out`.
fn formatted<S: Sink + ?Sized>(out: &mut S, args: fmt::Arguments<'_>) {
    fmt::Write::write_fmt(&mut Formatted(out), args).unwrap_or_default();
}

/// Writes `s` quoted, every character it escapes escaped: distinct strings write distinct text.
fn quoted<S: Sink + ?Sized>(out: &mut S, s: &str) {
    formatted(out, format_args!("{s:?}"));
}

/// Writes JSON text that is the same for equal instances. Object keys are sorted. A number is written by its value.
/// `1`, `1.0` and `1e0` are one number. So are `0` and `-0.0`.
fn canonical<S: Sink>(v: &Value, out: &mut S) {
    match v {
        Value::Array(items) => joined(out, ["[", "]"], items, canonical),
        Value::Object(o) => members(out, o.iter().map(|(k, x)| (k.as_str(), x)), canonical),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), ..) => out.text(itoa::Buffer::new().format(i)),
            (None, Some(u), _) => out.text(itoa::Buffer::new().format(u)),
            (None, None, Some(f)) => canonical_float(out, f),
            (None, None, None) => formatted(out, format_args!("{n}")),
        },
        Value::String(s) => quoted(out, s),
        Value::Null => out.text("null"),
        Value::Bool(b) => out.text(if *b { "true" } else { "false" }),
    }
}

/// Writes `items` with `write`, between `ends` and separated by commas.
fn joined<T, S: Sink>(
    out: &mut S,
    ends: [&str; 2],
    items: impl IntoIterator<Item = T>,
    mut write: impl FnMut(T, &mut S),
) {
    out.text(ends[0]);
    for (i, x) in items.into_iter().enumerate() {
        if i > 0 {
            out.text(",");
        }
        write(x, out);
    }
    out.text(ends[1]);
}

/// Writes the members of an object sorted by name, each value with `write`.
fn members<'a, T: 'a, S: Sink>(out: &mut S, members: impl Iterator<Item = (&'a str, &'a T)>, write: fn(&T, &mut S)) {
    let mut members: Vec<_> = members.collect();
    members.sort_unstable_by(|a, b| a.0.cmp(b.0));
    joined(out, ["{", "}"], members, |(k, x), out| {
        quoted(out, k);
        out.text(":");
        write(x, out);
    });
}

/// Returns a float as its shortest round-trip text. `Display` writes a whole float as the integer it equals (`1.0` as
/// `1`) and never in exponent form. Only `-0.0` needs a case of its own.
fn canonical_float<S: Sink + ?Sized>(out: &mut S, f: f64) {
    if f == 0.0 {
        out.text("0");
    } else {
        formatted(out, format_args!("{f}"));
    }
}

/// Writes `v` as [`canonical`] does.
fn canonical_content<S: Sink>(v: &Content<'_>, out: &mut S) {
    match v {
        Content::Seq(items) => joined(out, ["[", "]"], items, canonical_content),
        Content::Map(m) => members(out, m.iter().map(|(k, x)| (k.as_ref(), x)), canonical_content),
        Content::U64(u) => out.text(itoa::Buffer::new().format(*u)),
        Content::I64(i) => out.text(itoa::Buffer::new().format(*i)),
        Content::F64(f) => canonical_float(out, *f),
        Content::Null => out.text("null"),
        Content::Bool(b) => out.text(if *b { "true" } else { "false" }),
        Content::Str(s) => quoted(out, s),
        Content::Raw(text) => match crate::value::json::from_str::<Value>(text) {
            Ok(value) => canonical(&value, out),
            // Text that no value stores, such as `1e999`, equals only itself.
            Err(_) => out.text(text),
        },
    }
}

/// The most bytes a `char` takes in UTF-8.
const CHAR_BYTES: usize = 4;

thread_local! {
    /// The hashes of the members of the objects being hashed, innermost last: reused, so an item allocates nothing.
    static MEMBERS: RefCell<Vec<u128>> = const { RefCell::new(Vec::new()) };
}

/// Returns 16 bytes that stand for the canonical JSON of `x`, or `None` when it does not serialize as JSON.
pub(crate) fn fingerprint<T: Serialize + ?Sized>(x: &T) -> Option<u128> {
    let mut out = Fingerprint::new();
    let written = MEMBERS.with(|members| match members.try_borrow_mut() {
        Ok(mut members) => {
            members.clear();
            x.serialize(Hashing { out: &mut out, members: &mut members })
        }
        // Re-entered (a `Serialize` impl that takes a fingerprint itself): a stack of its own.
        Err(_) => x.serialize(Hashing { out: &mut out, members: &mut Vec::new() }),
    });
    written.ok().map(|()| out.finish())
}

/// A value that has no JSON form, such as a map key that is a list.
#[derive(Debug)]
struct NotJson;

impl fmt::Display for NotJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no JSON form")
    }
}

impl std::error::Error for NotJson {}

impl From<std::num::TryFromIntError> for NotJson {
    fn from(_: std::num::TryFromIntError) -> Self {
        Self
    }
}

impl From<serde_json::Error> for NotJson {
    fn from(_: serde_json::Error) -> Self {
        Self
    }
}

impl ser::Error for NotJson {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self
    }
}

/// The methods of a serializer that write an integer, each with the serializer's own `integer`.
macro_rules! integers {
    ($($method:ident: $ty:ty),*) => {$(
        fn $method(self, v: $ty) -> Result<(), NotJson> {
            self.integer(v);
            Ok(())
        }
    )*};
}

/// Hashes one value into `out` as [`canonical`] writes it.
struct Hashing<'a> {
    out: &'a mut Fingerprint,
    members: &'a mut Vec<u128>,
}

impl Hashing<'_> {
    fn integer(self, n: impl itoa::Integer) {
        self.out.text(itoa::Buffer::new().format(n));
    }

    fn float(self, v: f64) {
        // A float JSON cannot write is `null` in a `serde_json::Value`.
        if v.is_finite() {
            canonical_float(self.out, v);
        } else {
            self.out.text("null");
        }
    }

    /// Hashes the object of one member, `{"variant": value}`, as an externally tagged enum writes it.
    fn tagged<T: Serialize + ?Sized>(self, variant: &str, value: &T) -> Result<(), NotJson> {
        let start = self.members.len();
        let mut member = Fingerprint::new();
        quoted(&mut member, variant);
        member.text(":");
        value.serialize(Hashing { out: &mut member, members: self.members })?;
        self.members.push(member.finish());
        close_object(self.out, self.members, start);
        Ok(())
    }
}

/// Hashes the members of the object that starts at `start` of `members` as their count and their sorted hashes.
fn close_object(out: &mut Fingerprint, members: &mut Vec<u128>, start: usize) {
    let object = members.get_mut(start..).unwrap_or_default();
    object.sort_unstable();
    out.text("{");
    out.hash(object.len() as u128);
    for member in object.iter() {
        out.hash(*member);
    }
    out.text("}");
    members.truncate(start);
}

impl<'a> ser::Serializer for Hashing<'a> {
    type Ok = ();
    type Error = NotJson;
    type SerializeSeq = Items<'a>;
    type SerializeTuple = Items<'a>;
    type SerializeTupleStruct = Items<'a>;
    type SerializeTupleVariant = TaggedItems<'a>;
    type SerializeMap = Object<'a>;
    type SerializeStruct = Object<'a>;
    type SerializeStructVariant = TaggedMembers<'a>;

    integers!(
        serialize_i8: i8, serialize_i16: i16, serialize_i32: i32, serialize_i64: i64,
        serialize_u8: u8, serialize_u16: u16, serialize_u32: u32, serialize_u64: u64
    );

    fn serialize_bool(self, v: bool) -> Result<(), NotJson> {
        self.out.text(if v { "true" } else { "false" });
        Ok(())
    }
    fn serialize_i128(self, v: i128) -> Result<(), NotJson> {
        // `serde_json` has a number for it only in the range of `i64` or `u64`.
        if let Ok(n) = i64::try_from(v) {
            self.integer(n);
        } else {
            self.integer(u64::try_from(v)?);
        }
        Ok(())
    }
    fn serialize_u128(self, v: u128) -> Result<(), NotJson> {
        self.integer(u64::try_from(v)?);
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> Result<(), NotJson> {
        self.float(f64::from(v));
        Ok(())
    }
    fn serialize_f64(self, v: f64) -> Result<(), NotJson> {
        self.float(v);
        Ok(())
    }
    fn serialize_char(self, v: char) -> Result<(), NotJson> {
        quoted(self.out, v.encode_utf8(&mut [0; CHAR_BYTES]));
        Ok(())
    }
    fn serialize_str(self, v: &str) -> Result<(), NotJson> {
        quoted(self.out, v);
        Ok(())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<(), NotJson> {
        // A list of numbers, as in a `serde_json::Value`.
        self.out.text("[");
        for (i, b) in v.iter().enumerate() {
            if i > 0 {
                self.out.text(",");
            }
            self.out.text(itoa::Buffer::new().format(*b));
        }
        self.out.text("]");
        Ok(())
    }
    fn serialize_none(self) -> Result<(), NotJson> {
        self.serialize_unit()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<(), NotJson> {
        v.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), NotJson> {
        self.out.text("null");
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), NotJson> {
        self.serialize_unit()
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), NotJson> {
        self.serialize_str(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<(), NotJson> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<(), NotJson> {
        self.tagged(variant, v)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Items<'a>, NotJson> {
        self.out.text("[");
        Ok(Items { out: self.out, members: self.members, first: true })
    }
    fn serialize_tuple(self, len: usize) -> Result<Items<'a>, NotJson> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, _: &'static str, len: usize) -> Result<Items<'a>, NotJson> {
        self.serialize_tuple(len)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<TaggedItems<'a>, NotJson> {
        let start = self.members.len();
        let mut member = Fingerprint::new();
        quoted(&mut member, variant);
        member.text(":[");
        Ok(TaggedItems { out: self.out, members: self.members, member, start, first: true })
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Object<'a>, NotJson> {
        let start = self.members.len();
        Ok(Object { out: self.out, members: self.members, start, member: None, raw: false })
    }
    fn serialize_struct(self, name: &'static str, len: usize) -> Result<Object<'a>, NotJson> {
        let mut members = self.serialize_map(Some(len))?;
        // A number kept as written (`Decimal`): its one field is the JSON text.
        members.raw = name == RAW_VALUE;
        Ok(members)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<TaggedMembers<'a>, NotJson> {
        let start = self.members.len();
        let mut member = Fingerprint::new();
        quoted(&mut member, variant);
        member.text(":");
        let inner = self.members.len();
        Ok(TaggedMembers { out: self.out, members: self.members, member, start, inner })
    }
}

/// The items of a list.
struct Items<'a> {
    out: &'a mut Fingerprint,
    members: &'a mut Vec<u128>,
    first: bool,
}

impl Items<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        if !std::mem::take(&mut self.first) {
            self.out.text(",");
        }
        v.serialize(Hashing { out: self.out, members: self.members })
    }
}

impl ser::SerializeSeq for Items<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        self.item(v)
    }
    fn end(self) -> Result<(), NotJson> {
        self.out.text("]");
        Ok(())
    }
}

impl ser::SerializeTuple for Items<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        self.item(v)
    }
    fn end(self) -> Result<(), NotJson> {
        ser::SerializeSeq::end(self)
    }
}

impl ser::SerializeTupleStruct for Items<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        self.item(v)
    }
    fn end(self) -> Result<(), NotJson> {
        ser::SerializeSeq::end(self)
    }
}

/// The items of `{"variant": [...]}`: the list is the value of the one member.
struct TaggedItems<'a> {
    out: &'a mut Fingerprint,
    members: &'a mut Vec<u128>,
    member: Fingerprint,
    start: usize,
    first: bool,
}

impl ser::SerializeTupleVariant for TaggedItems<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        if !std::mem::take(&mut self.first) {
            self.member.text(",");
        }
        v.serialize(Hashing { out: &mut self.member, members: self.members })
    }
    fn end(mut self) -> Result<(), NotJson> {
        self.member.text("]");
        self.members.push(self.member.finish());
        close_object(self.out, self.members, self.start);
        Ok(())
    }
}

/// An object. Each member is hashed alone and its hash kept until the object ends.
struct Object<'a> {
    out: &'a mut Fingerprint,
    members: &'a mut Vec<u128>,
    start: usize,
    /// The member whose key is written and whose value is next.
    member: Option<Fingerprint>,
    /// The object is a number kept as written: its field is the text of the number.
    raw: bool,
}

impl Object<'_> {
    fn value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        let mut member = self.member.take().ok_or(NotJson)?;
        v.serialize(Hashing { out: &mut member, members: self.members })?;
        self.members.push(member.finish());
        Ok(())
    }
}

impl ser::SerializeMap for Object<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), NotJson> {
        let mut member = Fingerprint::new();
        key.serialize(Key(&mut member))?;
        member.text(":");
        self.member = Some(member);
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), NotJson> {
        self.value(v)
    }
    fn end(self) -> Result<(), NotJson> {
        close_object(self.out, self.members, self.start);
        Ok(())
    }
}

impl ser::SerializeStruct for Object<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), NotJson> {
        if self.raw {
            let text = crate::value::scalar::scalar_text(v).ok_or(NotJson)?;
            let number: Value = crate::value::json::from_str(&text)?;
            canonical(&number, self.out);
            return Ok(());
        }
        ser::SerializeMap::serialize_key(self, key)?;
        self.value(v)
    }
    fn end(self) -> Result<(), NotJson> {
        if self.raw {
            return Ok(());
        }
        ser::SerializeMap::end(self)
    }
}

/// The members of `{"variant": {...}}`: the inner object is the value of the one member.
struct TaggedMembers<'a> {
    out: &'a mut Fingerprint,
    members: &'a mut Vec<u128>,
    member: Fingerprint,
    /// Where the outer object of one member starts.
    start: usize,
    /// Where the members of the inner object start.
    inner: usize,
}

impl ser::SerializeStructVariant for TaggedMembers<'_> {
    type Ok = ();
    type Error = NotJson;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), NotJson> {
        let mut field = Fingerprint::new();
        quoted(&mut field, key);
        field.text(":");
        v.serialize(Hashing { out: &mut field, members: self.members })?;
        self.members.push(field.finish());
        Ok(())
    }
    fn end(mut self) -> Result<(), NotJson> {
        close_object(&mut self.member, self.members, self.inner);
        self.members.push(self.member.finish());
        close_object(self.out, self.members, self.start);
        Ok(())
    }
}

/// Hashes a map key as `serde_json` writes it: a string, or a number or bool as its text in quotes.
struct Key<'a>(&'a mut Fingerprint);

impl Key<'_> {
    fn text(self, s: &str) {
        quoted(self.0, s);
    }
    fn integer(self, n: impl itoa::Integer) {
        self.text(itoa::Buffer::new().format(n));
    }
}

impl ser::Serializer for Key<'_> {
    type Ok = ();
    type Error = NotJson;
    type SerializeSeq = Impossible<(), NotJson>;
    type SerializeTuple = Impossible<(), NotJson>;
    type SerializeTupleStruct = Impossible<(), NotJson>;
    type SerializeTupleVariant = Impossible<(), NotJson>;
    type SerializeMap = Impossible<(), NotJson>;
    type SerializeStruct = Impossible<(), NotJson>;
    type SerializeStructVariant = Impossible<(), NotJson>;

    integers!(
        serialize_i8: i8, serialize_i16: i16, serialize_i32: i32, serialize_i64: i64, serialize_i128: i128,
        serialize_u8: u8, serialize_u16: u16, serialize_u32: u32, serialize_u64: u64, serialize_u128: u128
    );

    fn serialize_bool(self, v: bool) -> Result<(), NotJson> {
        self.text(if v { "true" } else { "false" });
        Ok(())
    }
    fn serialize_f32(self, _: f32) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_f64(self, _: f64) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_char(self, v: char) -> Result<(), NotJson> {
        self.text(v.encode_utf8(&mut [0; CHAR_BYTES]));
        Ok(())
    }
    fn serialize_str(self, v: &str) -> Result<(), NotJson> {
        self.text(v);
        Ok(())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_none(self) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_unit(self) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), NotJson> {
        self.serialize_str(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<(), NotJson> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), NotJson> {
        Err(NotJson)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, NotJson> {
        Err(NotJson)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, NotJson> {
        Err(NotJson)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeTupleStruct, NotJson> {
        Err(NotJson)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, NotJson> {
        Err(NotJson)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, NotJson> {
        Err(NotJson)
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeStruct, NotJson> {
        Err(NotJson)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, NotJson> {
        Err(NotJson)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::fingerprint;

    /// Numbers that no value stores are not equal to each other or to `null`.
    #[test]
    fn raw_text_that_no_value_stores_equals_only_itself() {
        let text = |raw| super::content_text(&super::Content::Raw(raw));
        assert_eq!([text("1e999"), text("2e999"), text("1.50")], ["1e999", "2e999", "1.5"]);
    }

    /// A map key that is a unit variant of an enum is the name of the variant, as in JSON.
    #[test]
    fn a_unit_variant_key_is_its_name() {
        #[derive(serde::Serialize, PartialEq, Eq, PartialOrd, Ord)]
        enum Warehouse {
            Berlin,
            Hamburg,
        }
        let stock = std::collections::BTreeMap::from([(Warehouse::Berlin, 3), (Warehouse::Hamburg, 5)]);
        assert_eq!(fingerprint(&stock), fingerprint(&json!({"Berlin": 3, "Hamburg": 5})));
    }

    /// The fingerprint of a value is that of its JSON tree: the same for the same instance, whatever the order of
    /// the members or the spelling of a number.
    #[test]
    fn equal_instances_share_a_fingerprint() {
        #[derive(serde::Serialize)]
        struct Line {
            sku: u64,
            price: f64,
            tags: Vec<&'static str>,
        }
        let line = Line { sku: 7, price: 2.0, tags: vec!["honey"] };
        assert_eq!(fingerprint(&line), fingerprint(&json!({"tags": ["honey"], "price": 2, "sku": 7.0})));
        let nested = json!({"a": 1, "b": {"c": 2, "d": 3}});
        assert_eq!(fingerprint(&nested), fingerprint(&json!({"b": {"d": 3, "c": 2}, "a": 1})));
        assert_eq!(fingerprint(&json!(-0.0)), fingerprint(&json!(0)));
        assert_eq!(fingerprint(&f64::NAN), fingerprint(&json!(null)));
        let price: crate::Decimal = "12.50".parse().expect("a decimal");
        assert_eq!(fingerprint(&price), fingerprint(&json!(12.5)));
    }

    /// Values that differ get different fingerprints, also where only the nesting differs.
    #[test]
    fn different_instances_differ() {
        let values = [
            json!(null),
            json!(1),
            json!("1"),
            json!([1, 2]),
            json!([[1], 2]),
            json!({"a": 1}),
            json!({"a": "1"}),
            json!({"a": {"b": 1}}),
            json!({"a": {}, "b": 1}),
            json!({"a": 1, "b": 2}),
            json!([{"a": 1}, {"b": 2}]),
            json!([{"a": 1, "b": 2}]),
        ];
        for (i, a) in values.iter().enumerate() {
            for b in values.iter().skip(i + 1) {
                assert_ne!(fingerprint(a), fingerprint(b), "{a} and {b}");
            }
        }
    }

    /// An enum is hashed as the object `serde_json` makes of it.
    #[test]
    fn an_enum_is_its_object() {
        #[derive(serde::Serialize)]
        enum Shape {
            Jar(u8),
            Box { width: u8, depth: u8 },
            Pair(u8, u8),
        }
        assert_eq!(fingerprint(&Shape::Jar(3)), fingerprint(&json!({"Jar": 3})));
        let boxed = Shape::Box { width: 2, depth: 1 };
        assert_eq!(fingerprint(&boxed), fingerprint(&json!({"Box": {"depth": 1, "width": 2}})));
        assert_eq!(fingerprint(&Shape::Pair(1, 2)), fingerprint(&json!({"Pair": [1, 2]})));
    }

    /// Returns the fingerprint of the canonical text of `v`, written without a serializer. An object's is not this.
    fn of_text(v: &serde_json::Value) -> u128 {
        let mut out = super::Fingerprint::new();
        super::canonical(v, &mut out);
        out.finish()
    }

    /// Bytes, as `serde_bytes` serializes them.
    struct Bytes(&'static [u8]);

    impl serde::Serialize for Bytes {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_bytes(self.0)
        }
    }

    /// Each type of value is hashed as the canonical text of its JSON.
    #[test]
    fn each_type_is_hashed_as_its_text() {
        #[derive(serde::Serialize)]
        struct Unit;
        #[derive(serde::Serialize)]
        struct Sku(u8);
        #[derive(serde::Serialize)]
        struct Pair(u8, u8);
        #[derive(serde::Serialize)]
        enum Shape {
            Empty,
        }
        assert_eq!(fingerprint(&true), Some(of_text(&json!(true))));
        assert_eq!(fingerprint(&-5_i128), Some(of_text(&json!(-5))));
        assert_eq!(fingerprint(&i128::from(u64::MAX)), Some(of_text(&json!(u64::MAX))));
        assert_eq!(fingerprint(&5_u128), Some(of_text(&json!(5))));
        assert_eq!(fingerprint(&1.5_f32), Some(of_text(&json!(1.5))));
        assert_eq!(fingerprint(&'a'), Some(of_text(&json!("a"))));
        assert_eq!(fingerprint(&Bytes(&[1, 2, 3])), Some(of_text(&json!([1, 2, 3]))));
        assert_eq!(fingerprint(&None::<u8>), Some(of_text(&json!(null))));
        assert_eq!(fingerprint(&Some(1)), Some(of_text(&json!(1))));
        assert_eq!(fingerprint(&Unit), Some(of_text(&json!(null))));
        assert_eq!(fingerprint(&Shape::Empty), Some(of_text(&json!("Empty"))));
        assert_eq!(fingerprint(&Sku(7)), Some(of_text(&json!(7))));
        assert_eq!(fingerprint(&(1, "a")), Some(of_text(&json!([1, "a"]))));
        assert_eq!(fingerprint(&Pair(1, 2)), Some(of_text(&json!([1, 2]))));
        assert_eq!(fingerprint(&u128::MAX), None, "past the numbers of JSON");
    }

    /// An object of one member, `key: 1`.
    struct Keyed<K>(K);

    impl<K: serde::Serialize> serde::Serialize for Keyed<K> {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeMap as _;
            let mut map = s.serialize_map(Some(1))?;
            map.serialize_entry(&self.0, &1)?;
            map.end()
        }
    }

    /// A key is a string, or a number, bool or char as its text in quotes. Any other key has no JSON form.
    #[test]
    fn a_key_is_hashed_as_its_text() {
        #[derive(serde::Serialize)]
        struct Unit;
        #[derive(serde::Serialize)]
        struct Sku(u8);
        #[derive(serde::Serialize)]
        enum Shape {
            Jar(u8),
        }
        assert_eq!(fingerprint(&Keyed(7)), fingerprint(&json!({"7": 1})));
        assert_eq!(fingerprint(&Keyed(true)), fingerprint(&json!({"true": 1})));
        assert_eq!(fingerprint(&Keyed('a')), fingerprint(&json!({"a": 1})));
        assert_eq!(fingerprint(&Keyed(Sku(7))), fingerprint(&json!({"7": 1})));
        assert_eq!(fingerprint(&Keyed(1.5_f32)), None);
        assert_eq!(fingerprint(&Keyed(1.5_f64)), None);
        assert_eq!(fingerprint(&Keyed(Bytes(b"a"))), None);
        assert_eq!(fingerprint(&Keyed(None::<u8>)), None);
        assert_eq!(fingerprint(&Keyed(Some(1))), None);
        assert_eq!(fingerprint(&Keyed(())), None);
        assert_eq!(fingerprint(&Keyed(Unit)), None);
        assert_eq!(fingerprint(&Keyed(Shape::Jar(1))), None);
    }

    /// Items are separated by commas, and only between them.
    #[test]
    fn items_are_separated_by_commas() {
        assert_eq!(super::text(&json!([1, [2, 3]])), "[1,[2,3]]");
    }

    /// The first hash of a fingerprint is its high 64 bits and the second its low ones.
    #[test]
    fn a_fingerprint_is_both_hashes() {
        use std::hash::Hasher as _;
        let mut out = super::Fingerprint::new();
        super::Sink::text(&mut out, "1");
        let both = out.finish();
        assert_eq!((both >> 64, both & u128::from(u64::MAX)), (u128::from(out.0.finish()), u128::from(out.1.finish())));
    }
}
