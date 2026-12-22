//! Decoding tagged unions from a buffered value.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::integral::Ints;

/// Items reserved up front from a size hint. A hint is a claim of the input and not a promise worth memory.
const PREALLOCATE: usize = 64;

/// A buffered JSON-shaped value whose strings borrow from the input when they can.
#[derive(Debug, Clone, PartialEq)]
pub enum Content<'de> {
    /// `null`.
    Null,
    /// A boolean.
    Bool(bool),
    /// A non-negative integer.
    U64(u64),
    /// A negative integer.
    I64(i64),
    /// Any other number.
    F64(f64),
    /// A string.
    Str(Cow<'de, str>),
    /// An array.
    Seq(Vec<Self>),
    /// An object with its members in input order.
    Map(Vec<(Cow<'de, str>, Self)>),
    /// A JSON value as written from [`Content::exact`]. Its numbers keep their digits.
    Raw(&'de str),
}

impl<'de> Content<'de> {
    /// Returns the member `key` of an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            Self::Null
            | Self::Bool(_)
            | Self::U64(_)
            | Self::I64(_)
            | Self::F64(_)
            | Self::Str(_)
            | Self::Seq(_)
            | Self::Raw(_) => None,
        }
    }

    /// Returns the string value of the object's member `property`: a tagged union's discriminator. From raw text it is
    /// parsed without buffering the object.
    #[must_use]
    pub fn tag(&self, property: &str) -> Option<Cow<'_, str>> {
        match self {
            Self::Raw(text) => crate::json::read(text, false, |d| TagSeed(property).deserialize(d)).ok().flatten(),
            other @ (Self::Null
            | Self::Bool(_)
            | Self::U64(_)
            | Self::I64(_)
            | Self::F64(_)
            | Self::Str(_)
            | Self::Seq(_)
            | Self::Map(_)) => {
                let tag = other.get(property)?;
                // A member as written is decoded; one without an escape is borrowed from the text.
                let Self::Raw(text) = tag else { return tag.as_str().map(Cow::Borrowed) };
                if let Some(s) = plain(text) {
                    return Some(Cow::Borrowed(s));
                }
                crate::json::fits(text).map(Cow::Borrowed).or_else(|| crate::json::fits(text).map(Cow::Owned))
            }
        }
    }

    /// Returns the items of an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        if let Self::Seq(items) = self { Some(items) } else { None }
    }

    /// Returns the members of an object, each name with its value, in input order.
    #[must_use]
    pub fn as_object(&self) -> Option<impl Iterator<Item = (&str, &Self)> + Clone> {
        if let Self::Map(m) = self { Some(m.iter().map(|(k, v)| (&**k, v))) } else { None }
    }

    /// Whether this is an object with the member `key`.
    #[must_use]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Returns `value` as a buffer whose strings borrow from it.
    #[must_use]
    pub fn of(value: &'de Value) -> Self {
        Self::deserialize(value).unwrap_or(Self::Null)
    }

    /// Returns JSON text as a tree to look into, its strings borrowed from it where they need no unescaping. Integral
    /// floats are integers, as in a whole body. Errors: the text is no JSON value.
    pub fn parse(text: &'de str) -> Result<Self, serde_json::Error> {
        crate::json::from_str(text)
    }

    /// Returns the string if this is one.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        if let Self::Str(s) = self { Some(s) } else { None }
    }

    /// Returns a number as `serde_json` writes it in a `Value`. Empty for any other value.
    #[must_use]
    pub fn number_text(&self) -> String {
        match self {
            Self::U64(u) => u.to_string(),
            Self::I64(i) => i.to_string(),
            Self::F64(f) => serde_json::Number::from_f64(*f).map(|n| n.to_string()).unwrap_or_default(),
            Self::Null | Self::Bool(_) | Self::Str(_) | Self::Seq(_) | Self::Map(_) | Self::Raw(_) => String::new(),
        }
    }

    /// Returns the JSON kind for unions told apart by kind.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Raw(text) => raw_kind(text),
            Self::Null => Kind::Null,
            Self::Bool(_) => Kind::Bool,
            Self::U64(_) | Self::I64(_) => Kind::Integer,
            Self::F64(_) => Kind::Number,
            Self::Str(_) => Kind::String,
            Self::Seq(_) => Kind::Array,
            Self::Map(_) => Kind::Object,
        }
    }

    /// Returns `v` as a value that owns its strings.
    #[must_use]
    pub fn owned(v: Value) -> Content<'static> {
        Content::deserialize(v).unwrap_or(Content::Null)
    }

    /// Converts the value into a `serde_json::Value` (for `Other` variants).
    /// Errors: raw text that a `Value` cannot store, such as `1e999` or `"\ud800"`.
    pub fn into_value<E: de::Error>(self) -> Result<Value, E> {
        Ok(match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(b),
            Self::U64(n) => Value::from(n),
            Self::I64(n) => Value::from(n),
            Self::F64(n) => serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number),
            Self::Str(s) => Value::String(s.into_owned()),
            Self::Seq(a) => Value::Array(a.into_iter().map(Self::into_value).collect::<Result<_, E>>()?),
            Self::Map(m) => Value::Object(
                m.into_iter().map(|(k, v)| Ok((k.into_owned(), v.into_value()?))).collect::<Result<_, E>>()?,
            ),
            Self::Raw(text) => crate::json::from_str(text).map_err(|e| E::custom(crate::text::without_position(&e)))?,
        })
    }

    /// Returns the value as written when `d` is `serde_json` that parses a slice or a string. Otherwise it is buffered.
    /// A union whose branches contain a `Decimal` decodes from it. So the decimal keeps its digits. Errors: `d` fails.
    pub fn exact<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ContentVisitor::Exact.deserialize(d)
    }

    /// Returns an object with each member as [`Content::exact`] gives it, an array with each item so, or any other value
    /// buffered: one pass, and a branch decodes from it without parsing the value again. A value that can be a
    /// `Decimal` itself needs [`Content::exact`]: a number buffered loses digits. Errors: `d` fails.
    pub fn members<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ContentVisitor::Members.deserialize(d)
    }

    /// Decodes `T` from the buffered value.
    /// Errors: the value does not fit `T`.
    pub fn decode<T: Deserialize<'de>>(self) -> Result<T, serde_json::Error> {
        // Raw text is parsed in place; a buffer hands its strings over.
        if matches!(self, Self::Raw(_)) { self.decode_ref() } else { T::deserialize(self) }
    }

    /// Returns [`Content::decode`] wrapped by `wrap` (a variant such as `Self::Text`) with the error type that the
    /// caller returns. Errors: the value does not fit `T`.
    pub fn decode_into<T: Deserialize<'de>, U, E: de::Error>(&self, wrap: impl FnOnce(T) -> U) -> Result<U, E> {
        if in_trial() {
            return self.tried().map(wrap);
        }
        self.decode_ref().map(wrap).map_err(|e| {
            // Decoded again to say where inside the value it failed. The tracker of the whole body adds that.
            if let Some(pointer) = self.failure::<T>() {
                crate::path::nested_failure(pointer);
            }
            E::custom(e)
        })
    }

    /// Returns where inside the value decoding `T` fails, with the path tracked. `None` when it decodes.
    fn failure<T: Deserialize<'de>>(&self) -> Option<String> {
        if let Some(buffered) = self.buffered() {
            return buffered.failure::<T>();
        }
        let Self::Raw(text) = self else { return crate::path::deserialize::<_, T>(self).err().map(|(at, _)| at) };
        crate::json::reread(text.as_bytes(), |d| crate::path::deserialize::<_, T>(Ints(d, text.as_bytes())))
            .err()
            .map(|(at, _)| at)
    }

    /// Returns [`Content::members`] buffered at every depth, `None` for a value with no member or item as written. Its
    /// errors are found on it: the engine's error of a member quotes the text.
    fn buffered(&self) -> Option<Self> {
        let mut items: Box<dyn Iterator<Item = &Self>> = match self {
            Self::Map(m) => Box::new(m.iter().map(|(_, x)| x)),
            Self::Seq(items) => Box::new(items.iter()),
            Self::Null | Self::Bool(_) | Self::U64(_) | Self::I64(_) | Self::F64(_) | Self::Str(_) | Self::Raw(_) => {
                return None;
            }
        };
        if !items.any(|x| matches!(x, Self::Raw(_))) {
            return None;
        }
        self.clone().into_value::<serde_json::Error>().ok().map(Content::owned)
    }

    /// Returns the value decoded as `T` for a branch of a union, `None` when it does not fit. It builds no error message:
    /// [`explain`] does, when no branch fits.
    #[must_use]
    pub fn branch<T: Deserialize<'de>>(&self) -> Option<T> {
        let Self::Raw(text) = self else { return trial(|| T::deserialize(Probe(self)).ok()) };
        crate::json::fits(text)
    }

    /// Returns [`Content::branch`] inside a trial, which asks whether the value fits and not why: the error says nothing.
    fn tried<T: Deserialize<'de>, E: de::Error>(&self) -> Result<T, E> {
        self.branch().ok_or_else(|| E::custom(""))
    }

    /// Returns [`Content::decode`] without consuming the value.
    /// Errors: the value does not fit `T`.
    pub fn decode_ref<T: Deserialize<'de>>(&self) -> Result<T, serde_json::Error> {
        let Self::Raw(text) = self else {
            return T::deserialize(self).or_else(|e| self.buffered().map_or(Err(e), |b| T::deserialize(&b)));
        };
        crate::json::from_str(text)
    }
}

thread_local! {
    /// How many trials run on this thread: their errors have no text.
    static TRIALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs `f`, a trial whose errors write no text. A union that fails inside it records that it failed, not why.
pub(crate) fn trial<R>(f: impl FnOnce() -> R) -> R {
    /// Ends the trial, on a panic too.
    struct Ended;
    impl Drop for Ended {
        fn drop(&mut self) {
            TRIALS.set(TRIALS.get() - 1);
        }
    }
    TRIALS.set(TRIALS.get() + 1);
    let _ended = Ended;
    f()
}

/// Does a trial run on this thread?
pub(crate) fn in_trial() -> bool {
    TRIALS.get() > 0
}

/// Returns the value of raw text that is a string without an escape: it needs no engine to decode. The engine checked
/// the text when it captured it.
pub(crate) fn plain(text: &str) -> Option<&str> {
    text.strip_prefix('"').and_then(|s| s.strip_suffix('"')).filter(|s| !s.contains('\\'))
}

/// Returns what `f` reads from raw text straight from the engine, as a deserializer of the value whose integral floats
/// are integers, as in a whole body. Errors: `f` fails.
fn stream<'de, R>(
    text: &'de str,
    f: impl FnOnce(Ints<'de, &mut crate::json::Engine<'de>>) -> Result<R, crate::json::EngineError>,
) -> Result<R, serde_json::Error> {
    crate::json::read(text, false, |d| f(Ints(d, text.as_bytes()))).map_err(de::Error::custom)
}

/// The first branch of a union that failed to decode a value: [`explain`] of its type.
pub type FirstFailure = Option<fn(&Content<'_>) -> String>;

/// Returns why `v` does not decode as `T`, and records where inside `v` for the path tracker of the whole body.
pub fn explain<T: de::DeserializeOwned>(v: &Content<'_>) -> String {
    if let Some(pointer) = v.failure::<T>() {
        crate::path::nested_failure(pointer);
    }
    v.decode_ref::<T>().err().map(|e| e.to_string()).unwrap_or_default()
}

/// Returns the error of a union that decodes `v` with no branch: the error of the first branch that failed, which points
/// inside `v` where that branch fails, or "matches no variant" when no branch fits.
pub fn no_branch<E: de::Error>(keyword: crate::Keyword, v: &Content<'_>, first: FirstFailure) -> E {
    match first {
        Some(explain) => crate::violation::fail(keyword, Explained(explain, v)),
        None => crate::violation::fail(keyword, "matches no variant"),
    }
}

/// The error of the first branch that failed, found only when it is written: a union tried inside a branch of another
/// fails with an error that says nothing, and that error writes none.
struct Explained<'a, 'de>(fn(&Content<'_>) -> String, &'a Content<'de>);

impl fmt::Display for Explained<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&(self.0)(self.1))
    }
}

/// Whether a struct branch fits only when a member is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// The member must be there.
    Required,
    /// The member may be absent.
    Optional,
}

/// Whether an object can be a struct whose fields are `(name, presence, kinds)`.
///
/// Each field that must be present is, and each one present has one of its kinds (any kind when empty). An untagged
/// union checks a branch with it before decoding the branch. A branch that cannot fit is skipped, and its nested values
/// are not decoded only to fail at a field after them. A value that is not an object (raw text) is left to the decoder.
#[must_use]
pub fn fits_fields(v: &Content<'_>, fields: &[(&str, Presence, &[Kind])]) -> bool {
    if let Content::Raw(text) = v {
        // Raw text is read once for the kinds of these members. A value that is no object fits, as a buffered one.
        return stream(text, |d| d.deserialize_map(FieldsFit(fields))).unwrap_or(true);
    }
    let Content::Map(_) = v else { return true };
    fields.iter().all(|(name, presence, kinds)| match v.get(name) {
        None => *presence == Presence::Optional,
        Some(x) => kinds.is_empty() || kinds.contains(&x.kind()),
    })
}

/// Reads an object for [`fits_fields`]: each member it lists has one of its kinds, and each required one is there.
struct FieldsFit<'f>(&'f [(&'f str, Presence, &'f [Kind])]);

impl<'de> Visitor<'de> for FieldsFit<'_> {
    type Value = bool;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
        let Self(fields) = self;
        let mut seen = vec![false; fields.len()];
        let mut kinds_fit = true;
        // Every member is read: `serde_json` refuses an object left half decoded.
        while let Some(Key(k)) = map.next_key()? {
            match fields.iter().position(|(name, ..)| *name == k) {
                Some(i) if kinds_fit => {
                    let kind = map.next_value_seed(KindSeed)?;
                    kinds_fit = fields[i].2.is_empty() || fields[i].2.contains(&kind);
                    seen[i] = true;
                }
                Some(_) | None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(kinds_fit && fields.iter().zip(seen).all(|((_, presence, _), seen)| seen || *presence == Presence::Optional))
    }
}

/// Reads the JSON kind of a value from its raw text ([`stream`] asks the engine for it), which skips it.
struct KindSeed;

impl<'de> DeserializeSeed<'de> for KindSeed {
    type Value = Kind;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Kind, D::Error> {
        Content::exact(d).map(|v| v.kind())
    }
}

/// The members of an object that a branch of a union keeps.
#[derive(Debug, Clone, Copy)]
pub enum Members<'a> {
    /// The members that it declares.
    Declared(&'a [&'a str]),
    /// Every member: it keeps the rest too.
    All,
}

/// Returns how many members of the object `v` a branch keeps. Zero for a value that is no object.
///
/// An `anyOf` tries the branch that keeps the most first, so no member that a matching branch declares is lost.
#[must_use]
pub fn kept_members(v: &Content<'_>, kept: Members<'_>) -> usize {
    // Raw text keeps its numbers exact. Its names are counted from a buffered copy.
    if let Content::Raw(text) = v {
        return crate::json::from_str::<Content<'_>>(text).map_or(0, |buffered| kept_members(&buffered, kept));
    }
    v.as_object().map_or(0, |members| {
        members
            .filter(|(k, _)| match kept {
                Members::Declared(declared) => declared.contains(k),
                Members::All => true,
            })
            .count()
    })
}

/// The JSON kind of a buffered value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `null`.
    Null,
    /// A boolean.
    Bool,
    /// An integer.
    Integer,
    /// A non-integer number.
    Number,
    /// A string.
    String,
    /// An array.
    Array,
    /// An object.
    Object,
}

/// How a value is buffered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentVisitor {
    /// Every value at every depth.
    Buffered,
    /// For [`Content::exact`]: `serde_json` asked for the raw text answers with a one-entry map that contains it. Any
    /// other deserializer gives the value buffered.
    Exact,
    /// For [`Content::members`]: each member or item as [`Content::exact`].
    Members,
}

/// Buffers any value as it decodes.
const BUFFERED: ContentVisitor = ContentVisitor::Buffered;

impl ContentVisitor {
    /// Returns how a member or an item of the value is buffered.
    fn item(self) -> Self {
        if self == Self::Members { Self::Exact } else { BUFFERED }
    }
}

impl<'de> DeserializeSeed<'de> for ContentVisitor {
    type Value = Content<'de>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Content<'de>, D::Error> {
        match self {
            Self::Exact => d.deserialize_newtype_struct(crate::raw_value::RAW_VALUE, self),
            Self::Buffered | Self::Members => d.deserialize_any(self),
        }
    }
}

impl<'de> Visitor<'de> for ContentVisitor {
    type Value = Content<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Content<'de>, E> {
        Ok(Content::Bool(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Content<'de>, E> {
        Ok(Content::U64(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Content<'de>, E> {
        Ok(u64::try_from(v).map_or(Content::I64(v), Content::U64))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Content<'de>, E> {
        Ok(Content::F64(v))
    }

    fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Content<'de>, E> {
        Ok(Content::Str(Cow::Borrowed(v)))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Content<'de>, E> {
        Ok(Content::Str(Cow::Owned(v.to_owned())))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Content<'de>, E> {
        Ok(Content::Str(Cow::Owned(v)))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Content<'de>, E> {
        Ok(Content::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Content<'de>, E> {
        Ok(Content::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Content<'de>, D::Error> {
        self.visit_newtype_struct(d)
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Content<'de>, D::Error> {
        d.deserialize_any(if self == Self::Members { self } else { BUFFERED })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Content<'de>, A::Error> {
        let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(PREALLOCATE));
        while let Some(v) = seq.next_element_seed(self.item())? {
            out.push(v);
        }
        Ok(Content::Seq(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Content<'de>, A::Error> {
        let preallocate = map.size_hint().unwrap_or(0).min(PREALLOCATE);
        // Raw text arrives as a map of one entry: it gets no buffer.
        let mut out = vec![];
        if self == Self::Exact {
            let Some(Key(first)) = map.next_key()? else { return Ok(Content::Map(out)) };
            if first == crate::raw_value::RAW_VALUE {
                // Text `serde_json` had to copy (a reader) does not live long enough to borrow: buffered instead.
                let Key(text) = map.next_value()?;
                return match text {
                    Cow::Borrowed(text) => Ok(Content::Raw(text)),
                    Cow::Owned(text) => crate::json::from_str::<Value>(&text)
                        .map_err(de::Error::custom)?
                        .deserialize_any(BUFFERED)
                        .map_err(de::Error::custom),
                };
            }
            out.reserve(preallocate);
            out.push((first, map.next_value_seed(self.item())?));
        } else {
            out.reserve(preallocate);
        }
        while let Some(Key(k)) = map.next_key()? {
            out.push((k, map.next_value_seed(self.item())?));
        }
        Ok(Content::Map(out))
    }
}

/// Returns the JSON kind of `text`, a value as written. Its first character tells. For a number it also matters whether
/// it has a fraction or an exponent.
fn raw_kind(text: &str) -> Kind {
    let text = text.trim_start();
    match text.as_bytes().first() {
        Some(b'{') => Kind::Object,
        Some(b'[') => Kind::Array,
        Some(b'"') => Kind::String,
        Some(b't' | b'f') => Kind::Bool,
        Some(b'n') | None => Kind::Null,
        Some(_) if text.contains(['.', 'e', 'E']) => Kind::Number,
        Some(_) => Kind::Integer,
    }
}

/// [`Content::tag`] over raw text. It gives the string member that it refers to and skips every other member.
struct TagSeed<'p>(&'p str);

impl<'de> DeserializeSeed<'de> for TagSeed<'_> {
    type Value = Option<Cow<'de, str>>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for TagSeed<'_> {
    type Value = Option<Cow<'de, str>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut tag = None;
        // Every member is decoded with the tag too. `serde_json` refuses an object left half decoded.
        while let Some(Key(k)) = map.next_key()? {
            if tag.is_none() && k == self.0 {
                if let Content::Str(s) = map.next_value()? {
                    tag = Some(s);
                }
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(tag)
    }
}

/// Decodes a union whose branches are objects that all require the array `name` with the same items.
///
/// The items decode once, straight into `T`. `decide` picks the branch from the other members, with an empty array in
/// place of the items, and `put` gives them to the branch.
///
/// # Errors
/// The value is no object, an item does not decode or `decide` fails.
pub fn shared_items<'de, D: Deserializer<'de>, T: Deserialize<'de>, U>(
    d: D,
    name: &'static str,
    decide: impl FnOnce(Content<'de>) -> Result<U, D::Error>,
    put: impl FnOnce(&mut U, Vec<T>),
) -> Result<U, D::Error> {
    let (members, items) = d.deserialize_map(SharedItems(name, PhantomData))?;
    let mut out = decide(members)?;
    if let Some(items) = items {
        put(&mut out, items);
    }
    Ok(out)
}

/// The visitor of [`shared_items`]: the members as [`Content::members`] buffers them, and the items.
struct SharedItems<T>(&'static str, PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for SharedItems<T> {
    type Value = (Content<'de>, Option<Vec<T>>);

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let (mut members, mut items) = (vec![], None);
        while let Some(Key(k)) = map.next_key()? {
            let value = if k != self.0 {
                map.next_value_seed(ContentVisitor::Exact)?
            } else if items.replace(map.next_value()?).is_none() {
                Content::Seq(vec![])
            } else {
                return Err(de::Error::duplicate_field(self.0));
            };
            members.push((k, value));
        }
        Ok((Content::Map(members), items))
    }
}

/// Decodes `T` from `d`, with the JSON value as `d` gave it.
///
/// The value is parsed from its text when `d` is `serde_json` parsing a slice or a string. It is buffered when `d` gives
/// an object or an array otherwise (a `serde_json::Value`, a reader).
///
/// A checked type runs its checks on that value, members that `T` does not declare included, without writing `T` out
/// for them. A deserializer that gives a scalar or converts text (a form field, a multipart part) decodes `T` with its
/// hints, and gives no value.
///
/// # Errors
/// The value does not decode as `T`.
pub fn read_once<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<(T, Option<Content<'de>>), D::Error> {
    d.deserialize_newtype_struct(crate::raw_value::RAW_VALUE, ReadOnce(PhantomData))
}

/// Decodes `T` from `d` as [`read_once`] does, with the value buffered in one pass: `T` decodes from the buffer, not
/// from the text again.
///
/// A number buffered loses digits that a `Decimal` keeps: a type that holds one needs [`read_once`].
///
/// # Errors
/// The value does not decode as `T`.
pub fn read_buffered<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<(T, Option<Content<'de>>), D::Error> {
    d.deserialize_newtype_struct(crate::convert::BUFFERED, ReadBuffered(PhantomData))
}

/// The visitor of [`read_buffered`]. A union by kind decodes its branch from a value that it has already begun
/// ([`crate::by_kind`]): serde gives that one without a name, so each kind is buffered too.
struct ReadBuffered<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ReadBuffered<T> {
    type Value = (T, Option<Content<'de>>);

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        ReadOnce::buffered(Content::deserialize(d)?)
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
        ReadOnce::buffered(BUFFERED.visit_bool(v)?)
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
        ReadOnce::buffered(BUFFERED.visit_i64(v)?)
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
        ReadOnce::buffered(BUFFERED.visit_u64(v)?)
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
        ReadOnce::buffered(BUFFERED.visit_f64(v)?)
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
        ReadOnce::buffered(BUFFERED.visit_str(v)?)
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
        ReadOnce::buffered(BUFFERED.visit_string(v)?)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        ReadOnce::buffered(Content::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        ReadOnce::buffered(BUFFERED.visit_seq(seq)?)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        ReadOnce::buffered(BUFFERED.visit_map(map)?)
    }

    /// Wire text ([`crate::convert::newtype`]) decodes as `T` with its hints: buffered, it would lose them.
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        ReadOnce::plain(d)
    }
}

/// The visitor of [`read_once`].
struct ReadOnce<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> ReadOnce<T> {
    /// Returns `T` decoded from `d` with no value.
    fn plain<D: Deserializer<'de>, E: de::Error>(d: D) -> Result<(T, Option<Content<'de>>), E> {
        T::deserialize(d).map(|t| (t, None)).map_err(E::custom)
    }

    /// Returns `T` decoded from the buffered `content`, with `content`. Where inside it decoding fails is recorded for
    /// the tracker of the whole body.
    fn buffered<E: de::Error>(content: Content<'de>) -> Result<(T, Option<Content<'de>>), E> {
        if in_trial() {
            return content.tried().map(|t| (t, Some(content)));
        }
        match content.decode_ref::<T>() {
            Ok(t) => Ok((t, Some(content))),
            Err(e) => {
                if let Some(pointer) = content.failure::<T>() {
                    crate::path::nested_failure(pointer);
                }
                Err(E::custom(e))
            }
        }
    }
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for ReadOnce<T> {
    type Value = (T, Option<Content<'de>>);

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(Key(first)) = map.next_key()? else {
            return Self::buffered(Content::Map(vec![]));
        };
        if first == crate::raw_value::RAW_VALUE {
            let Key(text) = map.next_value()?;
            return match text {
                Cow::Borrowed(text) if in_trial() => {
                    let value = Content::Raw(text).tried()?;
                    Ok((value, Some(Content::parse(text).map_err(de::Error::custom)?)))
                }
                Cow::Borrowed(text) => match Content::Raw(text).decode_ref::<T>() {
                    Ok(value) => Ok((value, Some(Content::parse(text).map_err(de::Error::custom)?))),
                    // Read again to say where inside the value it failed. The tracker of the whole body adds that.
                    Err(e) => {
                        if let Some(pointer) = Content::Raw(text).failure::<T>() {
                            crate::path::nested_failure(pointer);
                        }
                        // The position in the value's own text says nothing: the reader of the body adds its own.
                        Err(de::Error::custom(crate::text::without_position(&e)))
                    }
                },
                // Text that `serde_json` had to copy (a reader) does not live long enough to run the checks on.
                Cow::Owned(text) => {
                    let value: Value = crate::json::from_str(&text).map_err(de::Error::custom)?;
                    Self::buffered(Content::owned(value))
                }
            };
        }
        let mut out = vec![(first, map.next_value()?)];
        while let Some(Key(k)) = map.next_key()? {
            out.push((k, map.next_value()?));
        }
        Self::buffered(Content::Map(out))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        T::deserialize(d).map(|t| (t, None))
    }

    // A deserializer that answers the raw value with its text (a converted form field) decodes `T` from that text as it
    // decodes any value.
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
        Self::plain(crate::convert::Convert(Value::String(v.to_owned())))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
        Self::plain(crate::convert::Convert(Value::String(v)))
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
        Self::plain(de::value::BoolDeserializer::<E>::new(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
        Self::plain(de::value::I64Deserializer::<E>::new(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
        Self::plain(de::value::U64Deserializer::<E>::new(v))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
        Self::plain(de::value::F64Deserializer::<E>::new(v))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Self::plain(de::value::UnitDeserializer::<E>::new())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        Self::buffered(Content::deserialize(de::value::SeqAccessDeserializer::new(seq))?)
    }
}

impl<'de> Deserialize<'de> for Content<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        BUFFERED.deserialize(d)
    }
}

/// An object key that is borrowed when possible.
pub(crate) struct Key<'de>(pub(crate) Cow<'de, str>);

impl<'de> Deserialize<'de> for Key<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Key<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object key")
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Key<'de>, E> {
                Ok(Key(Cow::Borrowed(v)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Key<'de>, E> {
                Ok(Key(Cow::Owned(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Key<'de>, E> {
                Ok(Key(Cow::Owned(v)))
            }
        }
        d.deserialize_str(V)
    }
}

impl<'de> Deserializer<'de> for Content<'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        match self {
            Self::Null => v.visit_unit(),
            Self::Bool(b) => v.visit_bool(b),
            Self::U64(n) => v.visit_u64(n),
            Self::I64(n) => v.visit_i64(n),
            Self::F64(n) => v.visit_f64(n),
            Self::Str(Cow::Borrowed(s)) => v.visit_borrowed_str(s),
            Self::Str(Cow::Owned(s)) => v.visit_string(s),
            Self::Raw(text) => stream(text, |d| d.deserialize_any(v)),
            Self::Seq(a) => {
                let mut seq = de::value::SeqDeserializer::new(a.into_iter());
                let out = v.visit_seq(&mut seq)?;
                seq.end()?;
                Ok(out)
            }
            Self::Map(m) => {
                let entries = m.into_iter().map(|(k, val)| (Content::Str(k), val));
                let mut map = de::value::MapDeserializer::new(entries);
                let out = v.visit_map(&mut map)?;
                map.end()?;
                Ok(out)
            }
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        match self {
            Self::Null | Self::Raw("null") => v.visit_none(),
            other @ (Self::Raw(_)
            | Self::Bool(_)
            | Self::U64(_)
            | Self::I64(_)
            | Self::F64(_)
            | Self::Str(_)
            | Self::Seq(_)
            | Self::Map(_)) => v.visit_some(other),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        v: V,
    ) -> Result<V::Value, serde_json::Error> {
        // Raw text answers a request for a raw value (a `Decimal`) with its text.
        if let Self::Raw(text) = self {
            return stream(text, |d| d.deserialize_newtype_struct(name, v));
        }
        // A buffered object or array answers a request for a raw value as itself, so a checked type's checks see
        // every member of it.
        if name == crate::raw_value::RAW_VALUE && matches!(self, Self::Map(_) | Self::Seq(_)) {
            return self.deserialize_any(v);
        }
        v.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, serde_json::Error> {
        match self {
            Self::Str(s) => v.visit_enum(de::value::StringDeserializer::new(s.into_owned())),
            Self::Raw(text) => stream(text, |d| d.deserialize_enum(name, variants, v)),
            other @ (Self::Null
            | Self::Bool(_)
            | Self::U64(_)
            | Self::I64(_)
            | Self::F64(_)
            | Self::Seq(_)
            | Self::Map(_)) => other.into_value::<serde_json::Error>()?.deserialize_enum(name, variants, v),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        if let Self::Raw(text) = self {
            return match plain(text) {
                Some(s) => v.visit_borrowed_str(s),
                None => stream(text, |d| d.deserialize_str(v)),
            };
        }
        self.deserialize_any(v)
    }

    fn deserialize_string<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        self.deserialize_str(v)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        if let Self::Raw(literal @ ("true" | "false")) = self {
            return v.visit_bool(literal == "true");
        }
        self.deserialize_any(v)
    }

    serde::forward_to_deserialize_any! {
        i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

impl<'de> de::IntoDeserializer<'de, serde_json::Error> for Content<'de> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

/// Borrowing view: untagged unions try each variant on the same buffer.
impl<'de> Deserializer<'de> for &Content<'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        match self {
            Content::Null => v.visit_unit(),
            Content::Bool(b) => v.visit_bool(*b),
            Content::U64(n) => v.visit_u64(*n),
            Content::I64(n) => v.visit_i64(*n),
            Content::F64(n) => v.visit_f64(*n),
            Content::Str(s) => KeyRef::<serde_json::Error>(s, PhantomData).deserialize_any(v),
            Content::Raw(text) => stream(text, |d| d.deserialize_any(v)),
            Content::Seq(a) => {
                let mut seq = de::value::SeqDeserializer::new(a.iter());
                let out = v.visit_seq(&mut seq)?;
                seq.end()?;
                Ok(out)
            }
            Content::Map(m) => {
                let mut map = de::value::MapDeserializer::new(
                    m.iter().map(|(k, val)| (KeyRef::<serde_json::Error>(k, PhantomData), val)),
                );
                let out = v.visit_map(&mut map)?;
                map.end()?;
                Ok(out)
            }
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        if matches!(self, Content::Null | Content::Raw("null")) { v.visit_none() } else { v.visit_some(self) }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        v: V,
    ) -> Result<V::Value, serde_json::Error> {
        if let Content::Raw(text) = self {
            return Content::Raw(text).deserialize_newtype_struct(name, v);
        }
        if name == crate::raw_value::RAW_VALUE && matches!(self, Content::Map(_) | Content::Seq(_)) {
            return self.deserialize_any(v);
        }
        v.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, serde_json::Error> {
        match self {
            Content::Str(s) => v.visit_enum(de::value::StrDeserializer::new(s)),
            Content::Raw(text) => Content::Raw(text).deserialize_enum(name, variants, v),
            other @ (Content::Null
            | Content::Bool(_)
            | Content::U64(_)
            | Content::I64(_)
            | Content::F64(_)
            | Content::Seq(_)
            | Content::Map(_)) => other.clone().deserialize_enum(name, variants, v),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        if let Content::Raw(text) = self { Content::Raw(text).deserialize_str(v) } else { self.deserialize_any(v) }
    }

    fn deserialize_string<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        self.deserialize_str(v)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, v: V) -> Result<V::Value, serde_json::Error> {
        if let Content::Raw(text) = self { Content::Raw(text).deserialize_bool(v) } else { self.deserialize_any(v) }
    }

    serde::forward_to_deserialize_any! {
        i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

impl<'de> de::IntoDeserializer<'de, serde_json::Error> for &Content<'de> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

/// The failure of [`Content::matches`]: it says no more, so a decode that fails costs no message.
#[derive(Debug)]
pub struct NoMatch;

impl fmt::Display for NoMatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("does not match")
    }
}

impl std::error::Error for NoMatch {}

/// A decode that failed for a reason of its own: no match.
impl From<serde_json::Error> for NoMatch {
    fn from(_: serde_json::Error) -> Self {
        Self
    }
}

impl de::Error for NoMatch {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self
    }
}

impl<'de> Content<'de> {
    /// Does the value decode as `T`? As [`Content::decode_ref`], but a failure builds no error message: a check that
    /// counts or excludes matches only asks yes or no.
    #[must_use]
    pub fn matches<T: Deserialize<'de>>(&self) -> bool {
        match self {
            // Integral floats are integers here as in a whole body.
            Self::Raw(_) => self.branch::<T>().is_some(),
            Self::Null
            | Self::Bool(_)
            | Self::U64(_)
            | Self::I64(_)
            | Self::F64(_)
            | Self::Str(_)
            | Self::Seq(_)
            | Self::Map(_) => trial(|| T::deserialize(Probe(self)).is_ok()),
        }
    }
}

/// A borrowed buffer decoded with [`NoMatch`] errors ([`Content::matches`]).
#[derive(Clone, Copy)]
struct Probe<'a, 'de>(&'a Content<'de>);

impl<'de> Deserializer<'de> for Probe<'_, 'de> {
    type Error = NoMatch;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, NoMatch> {
        match self.0 {
            Content::Null => v.visit_unit(),
            Content::Bool(b) => v.visit_bool(*b),
            Content::U64(n) => v.visit_u64(*n),
            Content::I64(n) => v.visit_i64(*n),
            Content::F64(n) => v.visit_f64(*n),
            Content::Str(s) => KeyRef::<NoMatch>(s, PhantomData).deserialize_any(v),
            Content::Raw(text) => stream(text, |d| d.deserialize_any(v)).map_err(NoMatch::from),
            Content::Seq(a) => {
                let mut seq = de::value::SeqDeserializer::new(a.iter().map(Probe));
                let out = v.visit_seq(&mut seq)?;
                seq.end()?;
                Ok(out)
            }
            Content::Map(m) => {
                let entries = m.iter().map(|(k, val)| (KeyRef::<NoMatch>(k, PhantomData), Probe(val)));
                let mut map = de::value::MapDeserializer::new(entries);
                let out = v.visit_map(&mut map)?;
                map.end()?;
                Ok(out)
            }
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, NoMatch> {
        if matches!(self.0, Content::Null) { v.visit_none() } else { v.visit_some(self) }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, NoMatch> {
        if let Content::Raw(text) = self.0 {
            return Content::Raw(text).deserialize_newtype_struct(name, v).map_err(NoMatch::from);
        }
        if name == crate::raw_value::RAW_VALUE && matches!(self.0, Content::Map(_) | Content::Seq(_)) {
            return self.deserialize_any(v);
        }
        v.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, NoMatch> {
        match self.0 {
            Content::Str(s) => v.visit_enum(de::value::StrDeserializer::new(s)),
            other @ (Content::Raw(_)
            | Content::Null
            | Content::Bool(_)
            | Content::U64(_)
            | Content::I64(_)
            | Content::F64(_)
            | Content::Seq(_)
            | Content::Map(_)) => other.deserialize_enum(name, variants, v).map_err(NoMatch::from),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

impl<'de> de::IntoDeserializer<'de, NoMatch> for Probe<'_, 'de> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

/// A buffered string, decoded with errors of type `E`. It is borrowed from the input when it was. Otherwise it is
/// copied.
pub(crate) struct KeyRef<'a, 'de, E>(pub(crate) &'a Cow<'de, str>, pub(crate) PhantomData<E>);

impl<'de, E: de::Error> Deserializer<'de> for KeyRef<'_, 'de, E> {
    type Error = E;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, E> {
        match self.0 {
            Cow::Borrowed(s) => v.visit_borrowed_str(s),
            Cow::Owned(s) => v.visit_str(s),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

impl<'de, E: de::Error> de::IntoDeserializer<'de, E> for KeyRef<'_, 'de, E> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use assert_matches::assert_matches;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Price {
        amount: crate::Decimal,
    }

    const BODY: &str = r#"{"amount": 12345678901234567.89}"#;

    /// How many times [`counted`] explained a failure.
    static EXPLAINED: AtomicUsize = AtomicUsize::new(0);

    /// Explains a failure and counts it.
    fn counted(_: &Content<'_>) -> String {
        EXPLAINED.fetch_add(1, Ordering::Relaxed);
        "has no `sku`".to_owned()
    }

    /// A union that no value matches: it fails as one does, with [`counted`] to explain it.
    #[derive(Debug)]
    struct Unmatched;

    impl<'de> Deserialize<'de> for Unmatched {
        fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
            Err(no_branch(crate::Keyword::OneOf, &Content::Null, Some(counted)))
        }
    }

    /// A union explains its failure only for an error that says why. Tried as a branch of another, it explains none.
    #[test]
    fn a_union_explains_its_failure_only_for_an_error_that_says_why() {
        assert!(Content::Map(vec![]).branch::<Unmatched>().is_none());
        assert_eq!(EXPLAINED.load(Ordering::Relaxed), 0);
        let e = serde_json::from_str::<Unmatched>("{}").unwrap_err();
        assert_eq!((e.to_string(), EXPLAINED.load(Ordering::Relaxed)), ("has no `sku`".to_owned(), 1));
    }

    /// A checked value inside a buffered one reads that value with every member, those its type drops included.
    #[test]
    fn read_once_inside_a_buffered_value_gives_every_member() {
        let text = r#"[{"sku": "kb-01", "quantity": 2}]"#;
        let parsed = Content::parse(text).unwrap();
        let (_, json) = read_once::<_, Vec<IgnoredAny>>(&parsed).unwrap();
        assert_eq!(
            json.map(|v| v.into_value::<serde_json::Error>().unwrap()),
            Some(serde_json::from_str(text).unwrap())
        );
        let (_, json) = read_once::<_, Vec<IgnoredAny>>(Content::parse(text).unwrap()).unwrap();
        assert_eq!(
            json.map(|v| v.into_value::<serde_json::Error>().unwrap()),
            Some(serde_json::from_str(text).unwrap())
        );
    }

    /// A branch keeps the members that it declares, or every one when it keeps the rest, whether the value is buffered
    /// or raw text.
    #[test]
    fn kept_counts_the_members_that_a_branch_keeps() {
        let text = r#"{"name": "Acacia honey", "price": 900}"#;
        let buffered: Content<'_> = serde_json::from_str(text).unwrap();
        let raw = Content::exact(&mut serde_json::Deserializer::from_str(text)).unwrap();
        for v in [&buffered, &raw] {
            assert_eq!(kept_members(v, Members::Declared(&["name"])), 1);
            assert_eq!(kept_members(v, Members::Declared(&["name", "price"])), 2);
            assert_eq!(kept_members(v, Members::All), 2);
        }
        assert_eq!(kept_members(&Content::Str("x".into()), Members::All), 0, "no object");
    }

    #[derive(Debug, Deserialize)]
    struct Fragile {
        #[expect(dead_code, reason = "decoded only to test whether a value matches")]
        fragile: bool,
    }

    /// `matches` says whether a value decodes as a type, from a buffer or from raw text, with no error to keep.
    #[test]
    fn matches_tells_whether_a_value_decodes() {
        let tree = Content::deserialize(&mut serde_json::Deserializer::from_str(r#"{"fragile": true}"#)).unwrap();
        assert!(tree.matches::<Fragile>());
        assert!(!tree.matches::<Vec<u8>>());
        let raw = Content::exact(&mut serde_json::Deserializer::from_str(r#"{"fragile": "no"}"#)).unwrap();
        assert!(!raw.matches::<Fragile>());
        assert!(Content::Str("x".into()).matches::<String>());
    }

    /// A raw string without an escape and the literals decode from their text alone, to the value the engine gives.
    #[test]
    fn a_plain_raw_value_decodes_as_the_engine_decodes_it() {
        assert_matches!(Content::Raw(r#""A-17""#).decode::<String>().as_deref(), Ok("A-17"));
        assert_matches!(Content::Raw(r#""A\u002d17""#).decode::<String>().as_deref(), Ok("A-17"), "escaped");
        assert_matches!(Content::Raw("true").decode::<bool>(), Ok(true));
        assert_matches!(Content::Raw("null").decode::<Option<u8>>(), Ok(None));
        assert_matches!(Content::Raw(r#""5""#).decode::<u8>(), Err(_), "a string is no number");
        assert_matches!(plain(r#""A-17""#), Some("A-17"));
        assert_matches!(plain(r#""A\"17""#), None);
        assert_matches!(plain("17"), None, "a number keeps the engine, for its digits");
    }

    #[test]
    fn exact_keeps_a_decimal_from_json_text_and_buffers_any_other_input() {
        let v = Content::exact(&mut serde_json::Deserializer::from_str(BODY)).unwrap();
        assert_matches!(v, Content::Raw(_));
        assert_eq!(v.kind(), Kind::Object);
        assert_eq!(v.decode_ref::<Price>().unwrap().amount.as_str(), "12345678901234567.89");
        let value: Value = serde_json::from_str(BODY).unwrap();
        let buffered = Content::exact(&value).unwrap();
        assert_matches!(buffered, Content::Map(_), "{buffered:?}");
    }

    #[test]
    fn raw_text_keeps_every_digit_through_the_integral_wrapper() {
        let mut d = serde_json::Deserializer::from_str(BODY);
        let v = Content::exact(Ints(&mut d, BODY.as_bytes())).unwrap();
        assert_matches!(v, Content::Raw(_));
        assert_eq!(v.decode_ref::<Price>().unwrap().amount.as_str(), "12345678901234567.89");
    }

    /// Whether a value arrived as raw text.
    #[derive(Debug)]
    struct Lent(bool);

    impl<'de> Deserialize<'de> for Lent {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            Content::exact(d).map(|v| Self(matches!(v, Content::Raw(_))))
        }
    }

    /// A string with an escape is lent from the body as raw text, as any other value: the first decode keeps it.
    #[test]
    fn a_string_with_an_escape_is_lent_from_the_body() {
        assert_matches!(crate::json::fits::<Lent>(r#""Panel \"Nova\"""#), Some(Lent(true)));
        assert_matches!(crate::json::fits::<Vec<Lent>>(r#"["a\tb", 1]"#).as_deref(), Some([Lent(true), Lent(true)]));
    }

    /// Returns `text` buffered member by member, as a union of the body buffers it.
    fn members(text: &str) -> Content<'_> {
        crate::json::read(text, true, |d| Content::members(Ints(d, text.as_bytes()))).unwrap()
    }

    #[derive(Debug, Deserialize)]
    struct Counts {
        counts: Vec<u32>,
    }

    /// Each member stays as written: a branch decodes a decimal with every digit, a tag with an escape decodes, and
    /// integral floats are integers.
    #[test]
    fn members_keep_their_text() {
        let v = members(r#"{"amount": 12345678901234567.89, "method": "card \"gold\"", "counts": [1.0, 2]}"#);
        assert_matches!(&v, Content::Map(m) if m.iter().all(|(_, x)| matches!(x, Content::Raw(_))));
        assert_eq!(v.branch::<Price>().unwrap().amount.as_str(), "12345678901234567.89");
        assert_eq!(v.tag("method").as_deref(), Some(r#"card "gold""#));
        assert_eq!(v.branch::<Counts>().unwrap().counts, [1, 2]);
        assert_matches!(members("[1, {}]"), Content::Seq(items) if matches!(items[..], [Content::Raw("1"), Content::Raw("{}")]));
    }

    /// A member that does not decode is explained as a buffered value would be: the message quotes none of the text
    /// around it.
    #[test]
    fn a_member_that_fails_is_explained_without_the_text() {
        let v = members(r#"{"counts": [1, "two"], "note": "kept"}"#);
        assert!(v.branch::<Counts>().is_none());
        assert_eq!(explain::<Counts>(&v), r#"invalid type: string "two", expected u32"#);
    }

    #[test]
    fn a_tag_is_read_from_raw_text_wherever_it_sits() {
        let late = r#"{"amount": 12345678901234567.89, "method": "card"}"#;
        let v = Content::exact(&mut serde_json::Deserializer::from_str(late)).unwrap();
        assert_eq!(v.tag("method").as_deref(), Some("card"));
        assert_eq!((v.tag("absent"), v.decode_ref::<Price>().unwrap().amount.as_str()), (None, "12345678901234567.89"));
        let buffered: Content<'_> = serde_json::from_str(late).unwrap();
        assert_eq!(buffered.tag("method").as_deref(), Some("card"));
    }

    #[test]
    fn the_kind_of_raw_text_is_read_from_its_start() {
        let kinds = [("1", Kind::Integer), ("-1.5", Kind::Number), ("2e3", Kind::Number), (" [1]", Kind::Array)];
        for (text, kind) in kinds {
            assert_eq!(raw_kind(text), kind, "{text}");
        }
        assert_eq!((raw_kind("\"x\""), raw_kind("true"), raw_kind("null")), (Kind::String, Kind::Bool, Kind::Null));
    }

    /// Raw text fits the members of a branch as a buffered object does: each required one is there with one of its
    /// kinds.
    #[test]
    fn raw_text_fits_the_members_of_a_branch() {
        let fields: &[(&str, Presence, &[Kind])] = &[
            ("refund", Presence::Required, &[Kind::Integer, Kind::Number]),
            ("records", Presence::Required, &[Kind::Array]),
            ("note", Presence::Optional, &[Kind::String]),
        ];
        for (text, fits) in [
            (r#"{"refund":4,"records":[{"title":"Panel \"Nova\""}],"tags":{"a":[1]}}"#, true),
            (r#"{"refund":4.5,"records":[],"note":"gift"}"#, true),
            (r#"{"exchange":4,"records":[]}"#, false),
            (r#"{"refund":"4","records":[]}"#, false),
            (r#"{"refund":4,"records":[],"note":7}"#, false),
            ("[1]", true),
        ] {
            let raw = Content::exact(&mut serde_json::Deserializer::from_str(text)).unwrap();
            assert_matches!(raw, Content::Raw(_));
            assert_eq!(fits_fields(&raw, fields), fits, "{text}");
            assert_eq!(fits_fields(&Content::parse(text).unwrap(), fields), fits, "{text} buffered");
        }
    }

    /// `owned` and `into_value` give back the value they were given, raw text included. A number writes as
    /// `serde_json` writes it, and any other value has no number text.
    #[test]
    fn a_value_survives_owned_and_into_value() {
        let value = serde_json::json!({"a": [null, true, 7, -7, 1.5, "x"], "b": {}});
        assert_matches!(Content::owned(value.clone()).into_value::<serde_json::Error>(), Ok(v) if v == value);
        let raw = Content::exact(&mut serde_json::Deserializer::from_str(r#"{"n": 1.50}"#)).unwrap();
        assert_matches!(raw.into_value::<serde_json::Error>(), Ok(v) if v == serde_json::json!({"n": 1.5}));
        let texts: Vec<String> =
            [Content::U64(7), Content::I64(-7), Content::F64(1.5), Content::F64(f64::NAN), Content::Null]
                .iter()
                .map(Content::number_text)
                .collect();
        assert_eq!(texts, ["7", "-7", "1.5", "", ""]);
    }

    /// An object without a field that must be present cannot fit.
    #[test]
    fn a_missing_field_does_not_fit() {
        let v = Content::Map(vec![("a".into(), Content::U64(1))]);
        assert!(!fits_fields(&v, &[("b", Presence::Required, &[])]));
        assert!(fits_fields(&v, &[("a", Presence::Required, &[])]));
        assert_eq!(NoMatch.to_string(), "does not match");
    }

    /// The items decode by the rules of JSON, and `decide` sees an empty array in their place. The array is sent once at
    /// most, and a value without it is for `decide` to refuse.
    #[test]
    fn shared_items_decode_apart_from_the_other_members() {
        let decode = |text: &str| {
            crate::json::read(text, false, |d| {
                let decide = |v: Content<'_>| Ok((v.into_value()?, vec![]));
                shared_items(d, "lines", decide, |out: &mut (Value, Vec<u8>), items| out.1 = items)
            })
            .map_err(|e| e.to_string())
        };
        let (others, lines) = decode(r#"{"id": 1.50, "lines": [1, 2], "note": {"a": []}}"#).unwrap();
        assert_eq!(others, serde_json::json!({"id": 1.5, "lines": [], "note": {"a": []}}));
        assert_eq!(lines, [1, 2]);
        assert_eq!(decode(r#"{"id": 1}"#).unwrap(), (serde_json::json!({"id": 1}), vec![]));
        assert!(decode(r#"{"lines": [1], "lines": [2]}"#).unwrap_err().contains("duplicate field `lines`"));
        assert!(decode(r#"{"lines": ["1"]}"#).is_err(), "a string is no number");
        assert!(decode("[[1]]").is_err(), "an array is no object");
    }
}
