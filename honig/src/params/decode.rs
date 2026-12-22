//! Reading a parameter value in its style: path, query, header and cookie.

use std::borrow::Cow;

use serde::Serialize;
use serde::de::{DeserializeOwned, Deserializer, Visitor};
use serde_json::{Map, Value};

use super::cookie_pairs;
use super::{EmptyValue, Explode, Query, QueryMedia, Shape, Style, form_text, parse_query, pct_decode};
use crate::json::push_multi;
use crate::message::lines;
use crate::{ClientError, Rejection, convert::Convert, convert::ConvertError, error::to_value};

/// Splits a parameter value in its style. `None` for an object member without `=` or a list of names and values
/// that ends on a name.
fn split_value(raw: &str, shape: Shape, explode: bool, sep: char) -> Option<Value> {
    Some(match shape {
        Shape::Primitive => Value::String(raw.to_owned()),
        // An empty value is the empty (RFC 6570 "undefined") list. Inside a
        // list an empty item is the empty string. `a,,b` has three items.
        Shape::Array if raw.is_empty() => Value::Array(vec![]),
        Shape::Array => Value::Array(raw.split(sep).map(|s| Value::String(s.to_owned())).collect()),
        Shape::Object if raw.is_empty() => Value::Object(Map::new()),
        Shape::Object if explode => Value::Object(
            raw.split(sep)
                .map(|kv| kv.split_once('=').map(|(k, v)| (k.to_owned(), Value::String(v.to_owned()))))
                .collect::<Option<_>>()?,
        ),
        Shape::Object => {
            let parts: Vec<&str> = raw.split(sep).collect();
            let pairs = parts.chunks(2).map(|pair| match pair {
                [k, v] => Some(((*k).to_owned(), Value::String((*v).to_owned()))),
                _ => None,
            });
            Value::Object(pairs.collect::<Option<_>>()?)
        }
    })
}

/// Percent-decodes every name and value of a path, header or cookie value in place. `None` when one is not UTF-8.
fn decode_parts(v: Value) -> Option<Value> {
    decode_escapes(v, false)
}

/// Percent-decodes every name and value in place, and in a query (`form`) a `+` to a space first. Text without an
/// escape stays as it is. `None` when one is not UTF-8.
fn decode_escapes(mut v: Value, form: bool) -> Option<Value> {
    let escaped = |s: &str| s.contains('%') || (form && s.contains('+'));
    let decode = |s: &str| if form { form_text(s).ok().map(Cow::into_owned) } else { pct_decode(s) };
    match &mut v {
        Value::String(s) if escaped(s) => *s = decode(s)?,
        Value::Array(a) => {
            for item in a.iter_mut() {
                *item = decode_escapes(item.take(), form)?;
            }
        }
        Value::Object(o) if o.keys().any(|k| escaped(k)) => {
            let decoded = std::mem::take(o).into_iter().map(|(k, v)| decode(&k).zip(decode_escapes(v, form)));
            *o = decoded.collect::<Option<_>>()?;
        }
        Value::Object(o) => {
            for (_, item) in o.iter_mut() {
                *item = decode_escapes(item.take(), form)?;
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
    Some(v)
}

/// Returns the error of a parameter at `at` whose value does not decode in its style.
fn malformed(at: &str) -> Rejection {
    Rejection::invalid(at, "does not decode in its style: a member without a value, or text that is not UTF-8")
}

/// Parses a raw (still percent-encoded) path segment.
///
/// # Errors
/// It does not decode in its style.
pub fn decode_path(
    raw: &str,
    at: &str,
    style: Style,
    shape: Shape,
    Explode(explode): Explode,
) -> Result<Value, Rejection> {
    let v = match style {
        Style::Label => {
            let body = raw.strip_prefix('.').unwrap_or(raw);
            let sep = if explode { '.' } else { ',' };
            split_value(body, shape, explode, sep)
        }
        Style::Matrix => {
            let body = raw.strip_prefix(';').unwrap_or(raw);
            match (shape, explode) {
                (Shape::Array, true) => body
                    .split(';')
                    .map(|p| p.split_once('=').map(|(_, v)| Value::String(v.to_owned())))
                    .collect::<Option<_>>()
                    .map(Value::Array),
                (Shape::Object, true) => split_value(body, shape, true, ';'),
                _ => body.split_once('=').and_then(|(_, v)| split_value(v, shape, false, ',')),
            }
        }
        // A Swagger 2.0 `collectionFormat` of a path array: split at its encoded separator, in either case of hex.
        Style::SpaceDelimited | Style::TabDelimited | Style::PipeDelimited if shape == Shape::Array => {
            let sep = style.delimiter().unwrap_or(",");
            let raw = raw.replace(&sep.to_ascii_lowercase(), sep);
            Some(Value::Array(raw.split(sep).map(|p| Value::String(p.to_owned())).collect()))
        }
        Style::Simple
        | Style::Form
        | Style::SpaceDelimited
        | Style::TabDelimited
        | Style::PipeDelimited
        | Style::DeepObject
        | Style::Cookie => split_value(raw, shape, explode, ','),
    };
    v.and_then(decode_parts).ok_or_else(|| malformed(at))
}

/// Returns the JSON text of a header declared with JSON `content` (`X-Rate: {"limit":10}`) for [`from_json_param`],
/// which refuses text that does not parse.
pub fn json_header(raw: &str) -> Value {
    Value::String(raw.trim().to_owned())
}

/// Returns a header declared with JSON `content`: the value as compact JSON text.
pub fn encode_json_header(v: &Value) -> Option<String> {
    (!v.is_null()).then(|| v.to_string())
}

/// Returns every line of a header as its own value.
///
/// `Set-Cookie` "can only use the
/// one-value-per-line form" (RFC 9110 section 5.3 and 3.2 Header Object). The
/// `Expires` of a cookie contains a comma. `None` when the header is absent. One
/// string for a schema that is no array. Otherwise an array.
pub fn header_lines(headers: &http::HeaderMap, name: &str, shape: Shape) -> Option<Value> {
    let lines: Vec<Value> = lines(headers, name).map(|v| Value::String(v.into_owned())).collect();
    match (lines.is_empty(), shape) {
        (true, Shape::Primitive | Shape::Array | Shape::Object) => None,
        (false, Shape::Array) => Some(Value::Array(lines)),
        (false, Shape::Primitive | Shape::Object) => lines.into_iter().next(),
    }
}

/// Parses a header value. `None` when the header is absent.
///
/// # Errors
/// It does not decode in its style.
pub fn decode_header(
    raw: Option<&str>,
    at: &str,
    style: Style,
    shape: Shape,
    Explode(explode): Explode,
) -> Result<Option<Value>, Rejection> {
    raw.map(|r| split_value(r.trim(), shape, explode, style.header_separator()).ok_or_else(|| malformed(at)))
        .transpose()
}

/// Returns an exploded form object without the keys of the operation's other query
/// parameters; `None` when nothing of its own is left.
#[must_use]
pub fn without_keys(v: Option<Value>, keys: &[&str]) -> Option<Value> {
    match v {
        Some(Value::Object(mut o)) => {
            for k in keys {
                o.remove(*k);
            }
            (!o.is_empty()).then_some(Value::Object(o))
        }
        other => other,
    }
}

/// Parses a query parameter from decoded query pairs.
///
/// # Errors
/// A parameter that carries one value (a scalar or a delimited array or object) is sent more than once.
pub fn decode_query(
    pairs: &Query<'_>,
    name: &'static str,
    at: &str,
    style: Style,
    shape: Shape,
    Explode(explode): Explode,
) -> Result<Option<Value>, Rejection> {
    // The values of the parameter are found again where needed. Nothing is collected.
    let values = || pairs.iter().filter(|(k, _, _)| k == name).map(|(_, v, _)| v.as_ref());
    let sent = || pairs.iter().filter(|(k, _, _)| k == name).map(|(_, _, s)| *s);
    let one_value = shape == Shape::Primitive
        || matches!(style, Style::SpaceDelimited | Style::PipeDelimited | Style::TabDelimited);
    if style != Style::DeepObject && one_value && values().nth(1).is_some() {
        return Err(repeated(at));
    }
    Ok(match (style, shape) {
        (Style::DeepObject, Shape::Array) => {
            let items: Vec<Value> = pairs
                .iter()
                .filter(|(k, _, _)| k.strip_prefix(name) == Some("[]"))
                .map(|(_, v, _)| Value::String(v.clone().into_owned()))
                .collect();
            // Items that hold objects come as `name[0][key]`: an object keyed by index, which decodes as a list.
            if items.is_empty() { decode_deep(pairs, name, at)? } else { Some(Value::Array(items)) }
        }
        (Style::DeepObject, _) => decode_deep(pairs, name, at)?,
        (_, Shape::Primitive) => values().next().map(|v| Value::String(v.to_owned())),
        (Style::SpaceDelimited, Shape::Array | Shape::Object) => split_one(values().next(), shape, ' ', at)?,
        (Style::PipeDelimited, Shape::Array | Shape::Object) => split_one(values().next(), shape, '|', at)?,
        (Style::TabDelimited, Shape::Array | Shape::Object) => split_one(values().next(), shape, '\t', at)?,
        (_, Shape::Array) => {
            let Some(first) = sent().next() else { return Ok(None) };
            if explode {
                Some(Value::Array(values().map(|v| Value::String(v.to_owned())).collect()))
            } else if values().nth(1).is_none() {
                split_sent(Some(first), shape, at)?
            } else {
                // `explode: false` sent exploded anyway (`tags=a&tags=b`) as some
                // clients do. Accept every value and not only the first.
                let mut items = vec![];
                for s in sent() {
                    if let Some(Value::Array(a)) = split_sent(Some(s), shape, at)? {
                        items.extend(a);
                    }
                }
                Some(Value::Array(items))
            }
        }
        (_, Shape::Object) => {
            if explode {
                // Exploded objects spread their properties over the whole query.
                let o: Map<String, Value> = pairs
                    .iter()
                    .map(|(k, v, _)| (k.clone().into_owned(), Value::String(v.clone().into_owned())))
                    .collect();
                (!o.is_empty()).then_some(Value::Object(o))
            } else {
                split_sent(sent().next(), shape, at)?
            }
        }
    })
}

/// Decodes a `deepObject` parameter from its `name[key]` pairs: nested keys nest objects and a repeated key is a list.
fn decode_deep(pairs: &Query<'_>, name: &str, at: &str) -> Result<Option<Value>, Rejection> {
    let mut root = Map::new();
    let mut any = false;
    for (k, v, _) in pairs {
        let Some(rest) = k.strip_prefix(name).filter(|r| r.starts_with('[')) else { continue };
        any = true;
        let keys: Vec<&str> = rest.split(['[', ']']).filter(|s| !s.is_empty()).collect();
        if keys.len() > MAX_DEPTH {
            return Err(Rejection::invalid(at, format!("is nested deeper than {MAX_DEPTH} levels")));
        }
        insert_deep(&mut root, &keys, v).map_err(|depth| {
            let mut pointer = at.to_owned();
            for k in keys.iter().take(depth) {
                pointer.push('/');
                pointer.push_str(&k.replace('~', "~0").replace('/', "~1"));
            }
            Rejection::invalid(pointer, "is both a value and an object")
        })?;
    }
    Ok(any.then_some(Value::Object(root)))
}

/// Splits the value of a comma-delimited query parameter at `at` as sent, when it is sent, and then decodes each part:
/// an escaped comma (`%2C`) stays inside its item.
fn split_sent(sent: Option<&str>, shape: Shape, at: &str) -> Result<Option<Value>, Rejection> {
    let split = |s| split_value(s, shape, false, ',').and_then(|v| decode_escapes(v, true));
    sent.map(|s| split(s).ok_or_else(|| malformed(at))).transpose()
}

/// Splits the one value of a delimited query parameter at `at`, when it is sent.
fn split_one(v: Option<&str>, shape: Shape, sep: char, at: &str) -> Result<Option<Value>, Rejection> {
    v.map(|v| split_value(v, shape, false, sep).ok_or_else(|| malformed(at))).transpose()
}

/// How deep a `deepObject` name may nest: as deep as a JSON body (`serde_json`'s limit), so no query decodes into a
/// value that the JSON decoder would refuse.
const MAX_DEPTH: usize = 128;

/// Sets `v` at the path `keys` of `root`. A loop: no input sets the depth of the stack. `Err` with the depth of the
/// first key that is both a value and an object, such as `b` in `a[b]=1&a[b][c]=2`.
fn insert_deep(root: &mut Map<String, Value>, keys: &[&str], v: &str) -> Result<(), usize> {
    let Some((last, path)) = keys.split_last() else { return Ok(()) };
    let mut node = root;
    for (depth, k) in path.iter().enumerate() {
        node = match node.entry((*k).to_owned()).or_insert_with(|| Value::Object(Map::new())) {
            Value::Object(m) => m,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
                return Err(depth + 1);
            }
        };
    }
    match node.get_mut(*last) {
        Some(Value::Object(_)) => return Err(keys.len()),
        Some(Value::Array(a)) => a.push(Value::String(v.to_owned())),
        Some(existing) => {
            let prev = existing.take();
            *existing = Value::Array(vec![prev, Value::String(v.to_owned())]);
        }
        None => {
            node.insert((*last).to_owned(), Value::String(v.to_owned()));
        }
    }
    Ok(())
}

/// Returns `v` with an empty query value made `empty` (`allowEmptyValue`).
pub fn empty_value(v: Option<Value>, empty: EmptyValue) -> Option<Value> {
    match (v, empty) {
        (Some(Value::String(s)), EmptyValue::True) if s.is_empty() => Some(Value::Bool(true)),
        (Some(Value::String(s)), EmptyValue::Absent) if s.is_empty() => None,
        (other, EmptyValue::True | EmptyValue::Kept | EmptyValue::Absent) => other,
    }
}

/// Parses the whole query string (3.2 `in: querystring`). A text one is the query string as it arrived, a JSON one its
/// text for [`from_json_param`].
///
/// # Errors
/// The query string is not percent-encoded UTF-8.
pub fn decode_querystring(raw_query: &str, at: &str, media: QueryMedia) -> Result<Option<Value>, Rejection> {
    if raw_query.is_empty() {
        return Ok(None);
    }
    match media {
        QueryMedia::Form => {
            let mut o = Map::new();
            for (k, v, _) in parse_query(raw_query) {
                push_multi(&mut o, k.into_owned(), Value::String(v.into_owned()));
            }
            Ok(Some(Value::Object(o)))
        }
        QueryMedia::Text => Ok(Some(Value::String(raw_query.to_owned()))),
        QueryMedia::Json | QueryMedia::AsIs => {
            pct_decode(raw_query).map(|s| Some(Value::String(s))).ok_or_else(|| malformed(at))
        }
    }
}

/// Parses a cookie parameter from (name, value) pairs.
///
/// # Errors
/// It does not decode in its style.
pub fn decode_cookie(
    header: Option<&str>,
    name: &str,
    at: &str,
    style: Style,
    shape: Shape,
    Explode(explode): Explode,
) -> Result<Option<Value>, Rejection> {
    // Borrowed (name, value) pairs. Only the cookie that was asked for is copied.
    let pairs = || cookie_pairs(header.unwrap_or(""));
    // `style: cookie` sends values as they are (3.2): only `form` percent-encodes them.
    let dec = |s: &str| if style == Style::Cookie { Some(s.to_owned()) } else { pct_decode(s) };
    let text = |s: &str| dec(s).map(Value::String).ok_or_else(|| malformed(at));
    Ok(match (shape, explode) {
        (Shape::Array, true) => {
            let vs: Vec<Value> = pairs().filter(|(k, _)| *k == name).map(|(_, v)| text(v)).collect::<Result<_, _>>()?;
            (!vs.is_empty()).then_some(Value::Array(vs))
        }
        (Shape::Object, true) => {
            Some(Value::Object(pairs().map(|(k, v)| Ok((k.to_owned(), text(v)?))).collect::<Result<_, Rejection>>()?))
        }
        // One string. It is decoded straight into the value and not split first.
        (Shape::Primitive, _) => pairs().find(|(k, _)| *k == name).map(|(_, v)| text(v)).transpose()?,
        _ => pairs()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| {
                let split = split_value(v, shape, false, ',');
                if style == Style::Cookie { split } else { split.and_then(decode_parts) }.ok_or_else(|| malformed(at))
            })
            .transpose()?,
    })
}

/// Returns the refusal of the value at `at`: the rule of `e` without the value that it quotes.
fn refused(at: &str, e: impl std::fmt::Display) -> Rejection {
    Rejection::invalid(at, crate::text::without_value(e))
}

/// Creates [`from_param`] for a scalar parameter given as its decoded text. `at` is where the parameter is in the
/// request (`/query/limit`): a violation points to it.
///
/// Numbers and booleans parse straight from the text with no `Value` and no allocation. Every other target decodes it
/// as [`Convert`] decodes a JSON string.
pub fn from_text<T: DeserializeOwned>(v: Option<Cow<'_, str>>, at: &str) -> Result<T, Rejection> {
    match v {
        None => from_param(None, at),
        Some(s) => T::deserialize(Text(s)).map_err(|e| refused(at, e)),
    }
}

/// Decodes a text body as `T`, the type of its schema, as [`from_text`] decodes a parameter. Invalid UTF-8 is replaced.
///
/// # Errors
/// The text is not a value of `T`: a string outside its limits, or not one of its values.
pub fn text_decode_as<T: DeserializeOwned, S: crate::text::DecodeSide>(side: S, body: &[u8]) -> Result<T, S::Error> {
    let text = crate::text::utf8_text(side, body)?;
    T::deserialize(Text(Cow::Borrowed(text))).map_err(|e| side.fail(crate::text::DecodeError::invalid(body, e)))
}

/// Returns the scalar path parameter at `at` (`/path/id`) as `T`. It is the `index`th variable of the matched
/// template.
///
/// # Errors
/// The parameter is absent or does not decode as `T`.
pub fn path_param<T: DeserializeOwned>(
    captures: &[&str],
    index: usize,
    style: Style,
    at: &str,
) -> Result<T, Rejection> {
    from_text(captures.get(index).map(|c| path_text(c, style).ok_or_else(|| malformed(at))).transpose()?, at)
}

/// Returns a scalar path segment's text: `.x` (label) and `;name=x` (matrix) unwrapped,
/// then percent-decoded (borrowed when there is nothing to decode). `None` when it is not UTF-8.
pub fn path_text(raw: &str, style: Style) -> Option<Cow<'_, str>> {
    let v = match style {
        Style::Label => raw.strip_prefix('.').unwrap_or(raw),
        Style::Matrix => raw.strip_prefix(';').unwrap_or(raw).split_once('=').map(|(_, v)| v).unwrap_or_default(),
        Style::Simple
        | Style::Form
        | Style::SpaceDelimited
        | Style::TabDelimited
        | Style::PipeDelimited
        | Style::DeepObject
        | Style::Cookie => raw,
    };
    pct_decode_cow(v)
}

/// Returns the text of a scalar query parameter. It is already decoded.
///
/// # Errors
/// The parameter is sent more than once (`a=1&a=2`). Servers disagree on which value counts. So none is picked.
pub fn query_text<'q>(pairs: &'q Query<'_>, name: &str, at: &str) -> Result<Option<Cow<'q, str>>, Rejection> {
    let mut values = pairs.iter().filter(|(k, _, _)| k == name).map(|(_, v, _)| v.as_ref());
    let first = values.next();
    if values.next().is_some() {
        return Err(repeated(at));
    }
    Ok(first.map(Cow::Borrowed))
}

/// Returns the items of an array query parameter, each decoded, as [`decode_query`] splits them. `None` when it is not
/// sent.
///
/// # Errors
/// A delimited parameter is sent more than once, or an item is not UTF-8.
pub fn query_list<'q>(
    pairs: &'q Query<'_>,
    name: &str,
    at: &str,
    style: Style,
    Explode(explode): Explode,
) -> Result<Option<Vec<Cow<'q, str>>>, Rejection> {
    let mut sent = pairs.iter().filter(|(k, _, _)| k == name).peekable();
    if sent.peek().is_none() {
        return Ok(None);
    }
    let split = |v: &'q str, sep| v.split(sep).filter(move |_| !v.is_empty());
    let delimiter = match style {
        Style::SpaceDelimited => ' ',
        Style::PipeDelimited => '|',
        Style::TabDelimited => '\t',
        Style::Form | Style::Simple | Style::Label | Style::Matrix | Style::DeepObject | Style::Cookie => {
            return if explode {
                Ok(Some(sent.map(|(_, v, _)| Cow::Borrowed(v.as_ref())).collect()))
            } else {
                // Split as sent, then decoded: an escaped comma (`%2C`) stays inside its item.
                let decoded = |item: &'q str| {
                    if item.contains(['%', '+']) {
                        form_text(item).map_err(|_not_utf8| malformed(at))
                    } else {
                        Ok(Cow::Borrowed(item))
                    }
                };
                let items = sent.flat_map(|(_, _, s)| split(s, ',')).map(decoded);
                items.collect::<Result<_, _>>().map(Some)
            };
        }
    };
    let (_, v, _) = sent.next().ok_or_else(|| malformed(at))?;
    if sent.next().is_some() {
        return Err(repeated(at));
    }
    Ok(Some(split(v, delimiter).map(Cow::Borrowed).collect()))
}

/// Creates [`from_param`] for an array parameter given as its decoded items, as [`from_text`] does for a scalar.
pub fn from_list<T: DeserializeOwned>(items: Option<Vec<Cow<'_, str>>>, at: &str) -> Result<T, Rejection> {
    match items {
        None => from_param(None, at),
        Some(items) => T::deserialize(List(items)).map_err(|e| refused(at, e)),
    }
}

/// Returns a parameter at `at` that carries one value but is sent more than once.
fn repeated(at: &str) -> Rejection {
    Rejection::invalid(at, "is sent more than once, but it carries one value")
}

/// Returns the trimmed text of a scalar header.
#[inline]
pub fn trimmed_header(raw: Cow<'_, str>) -> Cow<'_, str> {
    match raw {
        Cow::Borrowed(s) => Cow::Borrowed(s.trim()),
        Cow::Owned(s) => Cow::Owned(s.trim().to_owned()),
    }
}

/// Returns the text of a scalar cookie: percent-decoded unless `style` is `cookie`, which sends it as it is.
///
/// # Errors
/// The decoded text is not UTF-8.
pub fn cookie_text<'h>(
    header: Option<&'h str>,
    name: &str,
    at: &str,
    style: Style,
) -> Result<Option<Cow<'h, str>>, Rejection> {
    let Some(v) = header.and_then(|h| cookie_pairs(h).find(|(k, _)| *k == name).map(|(_, v)| v)) else {
        return Ok(None);
    };
    if style == Style::Cookie {
        return Ok(Some(Cow::Borrowed(v)));
    }
    pct_decode_cow(v).map(Some).ok_or_else(|| malformed(at))
}

/// Returns [`pct_decode`] that borrows when there is no `%`.
fn pct_decode_cow(s: &str) -> Option<Cow<'_, str>> {
    if s.contains('%') { pct_decode(s).map(Cow::Owned) } else { Some(Cow::Borrowed(s)) }
}

/// The methods of a deserializer of text that decode a struct, a tuple or an enum: as [`Convert`] decodes the text.
macro_rules! converted_compounds {
    () => {
        fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
            self.convert().deserialize_unit_struct(name, v)
        }

        fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, v: V) -> Result<V::Value, ConvertError> {
            self.convert().deserialize_tuple(len, v)
        }

        fn deserialize_tuple_struct<V: Visitor<'de>>(
            self,
            name: &'static str,
            len: usize,
            v: V,
        ) -> Result<V::Value, ConvertError> {
            self.convert().deserialize_tuple_struct(name, len, v)
        }

        fn deserialize_struct<V: Visitor<'de>>(
            self,
            name: &'static str,
            fields: &'static [&'static str],
            v: V,
        ) -> Result<V::Value, ConvertError> {
            self.convert().deserialize_struct(name, fields, v)
        }

        fn deserialize_enum<V: Visitor<'de>>(
            self,
            name: &'static str,
            variants: &'static [&'static str],
            v: V,
        ) -> Result<V::Value, ConvertError> {
            self.convert().deserialize_enum(name, variants, v)
        }
    };
}

/// The deserializer of [`from_text`].
pub(crate) struct Text<'a>(pub(crate) Cow<'a, str>);

impl Text<'_> {
    fn convert(self) -> Convert {
        Convert(Value::String(self.0.into_owned()))
    }
}

/// Text parsed as a number of `$ty` in the grammar of JSON, as [`crate::convert::number`] parses it everywhere.
macro_rules! text_num {
    ($method:ident, $visit:ident, $ty:ty, $format:literal, $ok:expr) => {
        fn $method<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
            match crate::convert::number::<$ty>(&self.0, $ok) {
                Some(n) => v.$visit(n),
                None => Err(crate::convert::not_a_number($format)),
            }
        }
    };
}

impl<'de> Deserializer<'de> for Text<'_> {
    type Error = ConvertError;

    crate::convert::numbers!(text_num);

    fn deserialize_bool<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        crate::convert::boolean(&self.0).map_or_else(|| Err(crate::convert::not_a_boolean()), |b| v.visit_bool(b))
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_some(self)
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_str(&self.0)
    }

    deserialize_through!(
        |this, v| this.convert(), v;
        deserialize_any,
        deserialize_i128,
        deserialize_u128,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_unit,
        deserialize_seq,
        deserialize_map,
        deserialize_ignored_any
    );

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        self.convert().deserialize_newtype_struct(name, v)
    }

    converted_compounds!();
}

/// The deserializer of [`from_list`]: a sequence of [`Text`].
struct List<'a>(Vec<Cow<'a, str>>);

impl List<'_> {
    fn convert(self) -> Convert {
        Convert(Value::Array(self.0.into_iter().map(|s| Value::String(s.into_owned())).collect()))
    }
}

impl<'de> Deserializer<'de> for List<'_> {
    type Error = ConvertError;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        let mut items = serde::de::value::SeqDeserializer::new(self.0.into_iter().map(Text));
        let out = v.visit_seq(&mut items)?;
        items.end()?;
        Ok(out)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        self.deserialize_any(v)
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        crate::convert::newtype(self, name, v)
    }

    deserialize_through!(
        |this, v| this.convert(), v;
        deserialize_bool,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_unit,
        deserialize_map,
        deserialize_identifier,
        deserialize_ignored_any
    );

    converted_compounds!();
}

impl serde::de::IntoDeserializer<'_, ConvertError> for Text<'_> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

/// Turns a parsed parameter into its typed value.
///
/// Missing becomes `null`. That is fine for `Option` and an error for required parameters. A missing one is decoded
/// strictly. The lenient [`Convert`] would decode `null` as an empty list. Then a required array would pass when it
/// was not sent. `at` is where the parameter is in the request (`/query/limit`): a violation points to it.
pub fn from_param<T: DeserializeOwned>(v: Option<Value>, at: &str) -> Result<T, Rejection> {
    match v {
        // Not sent: what the decoder says about `null` adds nothing.
        None => T::deserialize(Value::Null).map_err(|_not_optional| Rejection::invalid(at, "is required")),
        Some(v) => T::deserialize(Convert(v)).map_err(|e| refused(at, e)),
    }
}

/// Returns a parameter declared with JSON `content`: the value travels as JSON text.
pub fn json_param<T: Serialize>(v: &T) -> Result<Value, ClientError> {
    let j = to_value(v)?;
    Ok(if j.is_null() { Value::Null } else { Value::String(j.to_string()) })
}

/// Decodes a parameter value. The error points to the parameter by `at` (`/header/X-Filter`).
pub fn from_json_param<T: DeserializeOwned>(v: Option<Value>, at: &str) -> Result<T, Rejection> {
    match v {
        Some(Value::String(s)) => crate::json::from_str(&s).map_err(|e| refused(at, e)),
        other => from_param(other, at),
    }
}

#[cfg(test)]
mod tests {
    use super::{EmptyValue, Explode, QueryMedia, Shape, Style, decode_path};
    use serde_json::json;

    /// An empty object value is the empty object, exploded or not. `allowEmptyValue` turns only an empty value into
    /// `true` or leaves it absent.
    #[test]
    fn an_empty_value_is_the_empty_object_or_absent() {
        for explode in [true, false] {
            assert_eq!(super::split_value("", Shape::Object, explode, ','), Some(json!({})), "explode: {explode}");
        }
        for (empty, made) in [(EmptyValue::Absent, None), (EmptyValue::True, Some(json!(true)))] {
            assert_eq!(super::empty_value(Some(json!("chair")), empty), Some(json!("chair")));
            assert_eq!(super::empty_value(Some(json!("")), empty), made);
        }
    }

    /// A header with lines is one string, or an array of each.
    #[test]
    fn header_lines_are_a_string_or_an_array() {
        let mut headers = http::HeaderMap::new();
        assert_eq!(super::header_lines(&headers, "x-tag", Shape::Primitive), None);
        headers.append("x-tag", http::HeaderValue::from_static("a"));
        assert_eq!(super::header_lines(&headers, "x-tag", Shape::Primitive), Some(json!("a")));
        assert_eq!(super::header_lines(&headers, "x-tag", Shape::Array), Some(json!(["a"])));
    }

    /// A `deepObject` name nested past 128 levels is refused before it is decoded: on a 2 MB stack, as a server thread
    /// may have, 8000 levels would overflow it. 128 levels still decode.
    /// A number in a parameter is a JSON number, as it is in a list or a body.
    #[test]
    fn a_scalar_parameter_is_a_json_number() {
        let text = |t: &'static str| Some(std::borrow::Cow::Borrowed(t));
        for invalid in ["NaN", "inf", "-inf", "infinity", "1e999", "+5", " 5 ", "007"] {
            assert!(super::from_text::<f64>(text(invalid), "/q").is_err(), "{invalid} as f64");
            assert!(super::from_text::<i64>(text(invalid), "/q").is_err(), "{invalid} as i64");
        }
        assert_eq!(super::from_text::<i64>(text("5"), "/q").ok(), Some(5));
        assert_eq!(super::from_text::<i64>(text("-5"), "/q").ok(), Some(-5));
        assert_eq!(super::from_text::<f64>(text("5.0e0"), "/q").ok(), Some(5.0));
    }

    #[test]
    fn a_deep_object_key_that_is_a_value_and_an_object_is_refused() {
        for query in ["a[b]=1&a[b][c]=2", "a[b][c]=2&a[b]=1"] {
            let pairs = super::parse_query(query);
            let decoded = super::decode_query(&pairs, "a", "/query/a", Style::DeepObject, Shape::Object, Explode(true));
            let Err(reason) = decoded else { panic!("{query}: {decoded:?}") };
            assert!(format!("{reason:?}").contains("/query/a/b"), "{query}: {reason:?}");
        }
    }

    #[test]
    fn a_deep_object_nested_too_deep_is_refused() {
        let query = |levels: usize| format!("a{}=1", "[b]".repeat(levels));
        let decode = |levels: usize| {
            std::thread::Builder::new()
                .stack_size(2 << 20)
                .spawn(move || {
                    let q = query(levels);
                    let pairs = super::parse_query(&q);
                    super::decode_query(&pairs, "a", "/query/a", Style::DeepObject, Shape::Object, Explode(true))
                        .map(|v| v.is_some())
                })
                .expect("a thread")
                .join()
                .expect("no overflow")
        };
        assert!(decode(8000).is_err());
        assert_eq!(decode(128), Ok(true));
    }

    /// A JSON query string that does not parse is an error at its pointer, not an absent parameter.
    #[test]
    fn a_json_query_string_that_does_not_parse_is_refused() {
        let decode = |raw: &str| {
            let text = super::decode_querystring(raw, "/querystring/q", QueryMedia::Json)?;
            super::from_json_param::<serde_json::Value>(text, "/querystring/q")
        };
        assert!(decode("%7B").is_err());
        assert_eq!(decode("%7B%7D"), Ok(json!({})));
    }

    #[test]
    fn a_cookie_is_found_by_its_name() {
        assert_eq!(
            super::decode_cookie(Some("a=1; b=2"), "b", "/cookie/b", Style::Form, Shape::Primitive, Explode(true)),
            Ok(Some(json!("2")))
        );
    }

    #[test]
    fn a_label_object_splits_at_its_separator() {
        assert_eq!(
            decode_path(".a=1.b=2", "/path/p", Style::Label, Shape::Object, Explode(true)),
            Ok(json!({"a": "1", "b": "2"}))
        );
        assert_eq!(
            decode_path(".a,1,b,2", "/path/p", Style::Label, Shape::Object, Explode(false)),
            Ok(json!({"a": "1", "b": "2"}))
        );
    }

    /// A delimited style splits only an array in a path. Any other shape is one value.
    #[test]
    fn a_delimited_path_splits_only_an_array() {
        let path = |shape| decode_path("a%20b", "/path/p", Style::SpaceDelimited, shape, Explode(false)).ok();
        assert_eq!(path(Shape::Primitive), Some(json!("a b")));
        assert_eq!(path(Shape::Array), Some(json!(["a", "b"])));
    }

    /// `style: cookie` keeps a value as sent. `form` percent-decodes it.
    #[test]
    fn only_a_form_cookie_is_percent_decoded() {
        let cookie =
            |header, style, shape| super::decode_cookie(Some(header), "c", "/cookie/c", style, shape, Explode(false));
        assert_eq!(cookie("c=a%20b", Style::Cookie, Shape::Primitive).unwrap(), Some(json!("a%20b")));
        assert_eq!(cookie("c=a%20b", Style::Form, Shape::Primitive).unwrap(), Some(json!("a b")));
        assert_eq!(cookie("c=a%20b,d", Style::Cookie, Shape::Array).unwrap(), Some(json!(["a%20b", "d"])));
        assert_eq!(cookie("c=a%20b,d", Style::Form, Shape::Array).unwrap(), Some(json!(["a b", "d"])));
    }

    /// A parameter with JSON `content` is its JSON text. `null` is not sent.
    #[test]
    fn a_json_parameter_is_its_text() {
        assert_eq!(super::json_param(&json!({"a": 1})).unwrap(), json!("{\"a\":1}"));
        assert_eq!(super::json_param(&json!(null)).unwrap(), json!(null));
    }
}
