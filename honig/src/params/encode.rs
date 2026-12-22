//! Writing a parameter value in its style: path, query, header and cookie.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::{Map, Value};

use super::{Serialization, Style, pct_path, percent_encode, push_pct, push_pct_path};
use crate::auth::add_cookie;
use crate::text::push_all;
use crate::value::scalar::{scalar_ref, scalar_text};
use crate::{ClientError, Request, error::to_value};

/// Encodes a path parameter. Returns the percent-encoded segment text.
/// Errors: the value does not encode.
pub fn encode_path<T: Serialize + ?Sized>(name: &str, v: &T, enc: Serialization) -> Result<String, ClientError> {
    let Some(s) = scalar_text(v) else {
        let value = to_value(v)?;
        return Ok(encode_path_value(name, &value, enc, &object_order(&value, v)));
    };
    let e = pct_path(&s, enc.allow_reserved);
    Ok(match enc.style {
        Style::Label => format!(".{e}"),
        Style::Matrix => format!(";{name}={e}"),
        Style::Simple
        | Style::Form
        | Style::SpaceDelimited
        | Style::TabDelimited
        | Style::PipeDelimited
        | Style::DeepObject
        | Style::Cookie => e,
    })
}

/// Encodes a header value. `None` for null (absent).
///
/// Its style is `simple`, or for an array the delimited style of a Swagger 2.0 `collectionFormat`.
/// Errors: the value does not encode, or an item contains the separator.
pub fn encode_header<T: Serialize + ?Sized>(v: &T, enc: Serialization) -> Result<Option<String>, ClientError> {
    match scalar_text(v) {
        Some(s) => Ok(Some(s)),
        None => {
            let value = to_value(v)?;
            reject_separator(&value, &[enc.style.header_separator()], "header")?;
            Ok(encode_header_value(&value, enc, &object_order(&value, v)))
        }
    }
}

/// Appends encoded `key=value` pairs for a query parameter. Nulls are skipped.
/// Errors: the value does not encode.
pub fn encode_query<T: Serialize + ?Sized>(
    out: &mut Vec<String>,
    name: &str,
    v: &T,
    enc: Serialization,
) -> Result<(), ClientError> {
    match scalar_text(v) {
        Some(s) => out.push(format!("{}={}", percent_encode(name, false), percent_encode(&s, enc.allow_reserved))),
        None => {
            let value = to_value(v)?;
            if let Some(separator) = enc.style.separator() {
                reject_separator(&value, &[separator], name)?;
            }
            encode_query_value(out, name, &value, enc, &object_order(&value, v));
        }
    }
    Ok(())
}

/// Appends a `name=value` cookie pair. `Style::Cookie` sends the value as is.
/// Errors: the value does not encode.
pub fn encode_cookie<T: Serialize + ?Sized>(
    out: &mut Vec<String>,
    name: &str,
    v: &T,
    enc: Serialization,
) -> Result<(), ClientError> {
    match scalar_text(v) {
        Some(s) if enc.style == Style::Cookie => {
            reject_separator(&Value::String(s.clone()), COOKIE_RAW, name)?;
            out.push(format!("{name}={s}"));
        }
        Some(s) => out.push(format!("{name}={}", percent_encode(&s, false))),
        None => {
            let value = to_value(v)?;
            if enc.style == Style::Cookie {
                reject_separator(&value, COOKIE_RAW, name)?;
            }
            encode_cookie_value(out, name, &value, enc, &object_order(&value, v));
        }
    }
    Ok(())
}

/// What a raw `cookie` style value cannot hold: the characters that end a cookie or a list in it (RFC 6265).
const COOKIE_RAW: &[char] = &[';', ',', ' '];

/// Fails when a text in `v` holds a character of `separators`: an item or a key that holds the character that its style
/// splits on would arrive as two. A scalar that is not text, and a list or object of such, hold none.
fn reject_separator(v: &Value, separators: &[char], name: &str) -> Result<(), ClientError> {
    let holds = |t: &Cow<'_, str>| t.contains(separators);
    let found = match v {
        Value::Array(a) => a.iter().map(scalar_ref).find(holds),
        Value::Object(o) => o.iter().flat_map(|(k, x)| [Cow::Borrowed(k.as_str()), scalar_ref(x)]).find(holds),
        Value::String(s) => Some(Cow::Borrowed(s.as_str())).filter(holds),
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    };
    match found {
        Some(t) => Err(ClientError::Encode(format!(
            "`{name}`: `{t}` holds a character that separates the items of its style, so it would arrive as several"
        ))),
        None => Ok(()),
    }
}

/// Returns [`key_order`] of `v` when its `value` is an object. A null, a scalar or a list has no keys: they cost no
/// round trip through JSON text.
fn object_order<T: Serialize + ?Sized>(value: &Value, v: &T) -> Vec<String> {
    if value.is_object() { key_order(v) } else { Vec::new() }
}

pub(crate) use super::keys::{key_order, members};

/// Returns the entries of an object in `order`. RFC 6570 expands an associative array in
/// its own order. Keys that `order` lacks follow in sorted order. A `null` member is undefined (RFC 6570 section 2.3),
/// so no style writes it.
pub(crate) fn ordered<'a>(o: &'a Map<String, Value>, order: &[String]) -> Vec<(&'a String, &'a Value)> {
    // One lookup per key: scanning `order` for each would make a map with many entries quadratic.
    let rank: std::collections::BTreeMap<&str, usize> =
        order.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    let mut out: Vec<_> = o.iter().filter(|(_, v)| !v.is_null()).collect();
    out.sort_by_cached_key(|(k, _)| rank.get(k.as_str()).copied().unwrap_or(usize::MAX));
    out
}

/// Writes text into a parameter value: percent-encoded, or as it is.
type Write<'a> = &'a dyn Fn(&mut String, &str);

/// Writes `items` separated by `sep`.
fn push_items(out: &mut String, items: &[Value], sep: &str, e: Write<'_>) {
    for (i, x) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        e(out, &scalar_ref(x));
    }
}

/// Writes `members` separated by `sep`, each key joined to its value by `between`.
fn push_members(out: &mut String, members: &[(&String, &Value)], between: &str, sep: &str, e: Write<'_>) {
    for (i, (k, x)) in members.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        e(out, k);
        out.push_str(between);
        e(out, &scalar_ref(x));
    }
}

/// Writes exploded object members as `<prefix>key=value` each. Label is `.k=v.k2=v2`. Matrix is `;k=v;k2=v2`.
fn pairs(out: &mut String, prefix: &str, members: &[(&String, &Value)], e: Write<'_>) {
    for (k, x) in members {
        out.push_str(prefix);
        e(out, k);
        out.push('=');
        e(out, &scalar_ref(x));
    }
}

fn encode_path_value(name: &str, v: &Value, enc: Serialization, order: &[String]) -> String {
    let Serialization { style, explode, allow_reserved } = enc;
    let e = |out: &mut String, s: &str| push_pct_path(out, s, allow_reserved);
    let mut out = String::new();
    match (style, v) {
        // An undefined value expands to nothing with no prefix (3.2.1 Style
        // Examples after RFC 6570 section 2.3). It is not `.` or `;name=`.
        (Style::Label | Style::Matrix, Value::Null) => {}
        (Style::Label, Value::Array(a)) => {
            out.push('.');
            push_items(&mut out, a, if explode { "." } else { "," }, &e);
        }
        (Style::Label, Value::Object(o)) if explode => pairs(&mut out, ".", &ordered(o, order), &e),
        (Style::Label, x) => {
            out.push('.');
            simple(&mut out, x, false, &e, order);
        }
        // A Swagger 2.0 `collectionFormat` of a path array: its separator, encoded.
        (Style::SpaceDelimited | Style::PipeDelimited | Style::TabDelimited, Value::Array(a)) => {
            push_items(&mut out, a, style.delimiter().unwrap_or(","), &e);
        }
        (Style::Matrix, Value::Array(a)) if explode => {
            for x in a {
                push_all(&mut out, &[";", name, "="]);
                e(&mut out, &scalar_ref(x));
            }
        }
        (Style::Matrix, Value::Object(o)) if explode => pairs(&mut out, ";", &ordered(o, order), &e),
        (Style::Matrix, x) => {
            push_all(&mut out, &[";", name, "="]);
            simple(&mut out, x, false, &e, order);
        }
        (_, x) => simple(&mut out, x, explode, &e, order),
    }
    out
}

/// Writes `v` in the `simple` style: items and members joined with commas.
fn simple(out: &mut String, v: &Value, explode: bool, e: Write<'_>, order: &[String]) {
    match v {
        Value::Array(a) => push_items(out, a, ",", e),
        Value::Object(o) => push_members(out, &ordered(o, order), if explode { "=" } else { "," }, ",", e),
        x @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => e(out, &scalar_ref(x)),
    }
}

fn encode_header_value(v: &Value, enc: Serialization, order: &[String]) -> Option<String> {
    let as_is = |out: &mut String, s: &str| out.push_str(s);
    let mut out = String::new();
    match v {
        Value::Null => return None,
        Value::Array(a) if enc.style.delimiter().is_some() => {
            push_items(&mut out, a, &enc.style.header_separator().to_string(), &as_is);
        }
        Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Object(_) => {
            simple(&mut out, v, enc.explode, &as_is, order);
        }
    }
    Some(out)
}

pub(crate) fn encode_query_value(out: &mut Vec<String>, name: &str, v: &Value, enc: Serialization, order: &[String]) {
    let Serialization { style, explode, allow_reserved } = enc;
    let e = |out: &mut String, s: &str| push_pct(out, s, allow_reserved);
    let key = percent_encode(name, false);
    let start = || {
        let mut pair = String::with_capacity(key.len() + 1);
        push_all(&mut pair, &[&key, "="]);
        pair
    };
    match (style, v) {
        (_, Value::Null) => {}
        (Style::DeepObject, Value::Object(_) | Value::Array(_)) => deep(out, &key, v, &e, order),
        (_, Value::Array(a)) if explode && style.delimiter().is_none() => {
            for x in a {
                let mut pair = start();
                e(&mut pair, &scalar_ref(x));
                out.push(pair);
            }
        }
        (_, Value::Array(a)) => {
            let mut pair = start();
            push_items(&mut pair, a, style.delimiter().unwrap_or(","), &e);
            out.push(pair);
        }
        // Delimited objects join keys and values with the delimiter of their arrays: `color=R%20100%20G%20200`
        // (3.2 section 4.12.6). Other exploded objects send a pair per key. The rest join with commas.
        (_, Value::Object(o)) => {
            let members = ordered(o, order);
            match style.delimiter() {
                None if explode => {
                    for (k, x) in members {
                        let mut pair = String::new();
                        e(&mut pair, k);
                        pair.push('=');
                        e(&mut pair, &scalar_ref(x));
                        out.push(pair);
                    }
                }
                sep => {
                    let sep = sep.unwrap_or(",");
                    let mut pair = start();
                    push_members(&mut pair, &members, sep, sep, &e);
                    out.push(pair);
                }
            }
        }
        (_, x) => {
            let mut pair = start();
            e(&mut pair, &scalar_ref(x));
            out.push(pair);
        }
    }
}

fn deep(out: &mut Vec<String>, prefix: &str, v: &Value, e: Write<'_>, order: &[String]) {
    match v {
        Value::Object(o) => {
            for (k, x) in ordered(o, order) {
                let mut nested = String::new();
                push_all(&mut nested, &[prefix, "%5B"]);
                push_pct(&mut nested, k, false);
                nested.push_str("%5D");
                deep(out, &nested, x, e, &[]);
            }
        }
        // `deepObject` is defined for objects. An array of scalars sends `name[]=item` and an array that holds an
        // object or an array sends `name[0][key]=item`: the forms that servers of that style read.
        Value::Array(a) => {
            let indexed = a.iter().any(|x| x.is_object() || x.is_array());
            for (i, x) in a.iter().enumerate() {
                let mut nested = String::new();
                if indexed {
                    push_all(&mut nested, &[prefix, "%5B", &i.to_string(), "%5D"]);
                } else {
                    push_all(&mut nested, &[prefix, "%5B%5D"]);
                }
                deep(out, &nested, x, e, &[]);
            }
        }
        Value::Null => {}
        x @ (Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
            let mut pair = String::new();
            push_all(&mut pair, &[prefix, "="]);
            e(&mut pair, &scalar_ref(x));
            out.push(pair);
        }
    }
}

fn encode_cookie_value(out: &mut Vec<String>, name: &str, v: &Value, enc: Serialization, order: &[String]) {
    let Serialization { style, explode, .. } = enc;
    let raw = style == Style::Cookie;
    let e = |out: &mut String, s: &str| if raw { out.push_str(s) } else { push_pct(out, s, false) };
    let start = |key: &str| {
        let mut pair = String::new();
        push_all(&mut pair, &[key, "="]);
        pair
    };
    match v {
        Value::Null => {}
        Value::Array(a) if explode => {
            for x in a {
                let mut pair = start(name);
                e(&mut pair, &scalar_ref(x));
                out.push(pair);
            }
        }
        Value::Object(o) if explode => {
            for (k, x) in ordered(o, order) {
                let mut pair = start(k);
                e(&mut pair, &scalar_ref(x));
                out.push(pair);
            }
        }
        x @ (Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Object(_)) => {
            let mut pair = start(name);
            simple(&mut pair, x, false, &e, order);
            out.push(pair);
        }
    }
}

/// Sets the `Cookie` header from `name=value` pairs.
///
/// # Errors
/// A pair contains a line break or another control character.
pub fn set_cookies(req: &mut Request, pairs: Vec<String>) -> Result<(), ClientError> {
    let mut joined = String::new();
    for p in pairs {
        if !joined.is_empty() {
            joined.push_str("; ");
        }
        joined.push_str(&p);
    }
    if joined.is_empty() { Ok(()) } else { add_cookie(req, &joined) }
}

#[cfg(test)]
mod tests {
    #[derive(serde::Serialize)]
    struct Pair {
        b: u8,
        a: u8,
    }

    /// A `null` member is undefined in every location: no style writes its key.
    #[test]
    fn a_null_member_is_left_out_everywhere() {
        use super::{Serialization, Style, encode_cookie, encode_header, encode_path, encode_query};
        let order = serde_json::json!({"discount": null, "quantity": 1});
        let form = Serialization { style: Style::Form, explode: true, allow_reserved: false };
        let mut query = vec![];
        encode_query(&mut query, "line", &order, form).unwrap();
        assert_eq!(query, ["quantity=1"]);
        assert_eq!(encode_path("line", &order, Serialization::SIMPLE).unwrap(), "quantity,1");
        assert_eq!(encode_header(&order, Serialization::SIMPLE).unwrap().as_deref(), Some("quantity,1"));
        let mut cookie = vec![];
        encode_cookie(&mut cookie, "line", &order, form).unwrap();
        assert_eq!(cookie, ["quantity=1"]);
    }

    /// A `deepObject` array is sent as `name[]=item` and decodes back from that form.
    #[test]
    fn a_deep_object_array_is_sent_with_empty_brackets() {
        use super::{Serialization, Style, encode_query};
        use crate::params::{Explode, Shape, decode_query, parse_query};
        let mut query = vec![];
        let deep = Serialization { style: Style::DeepObject, explode: true, allow_reserved: false };
        encode_query(&mut query, "expand", &["customer", "invoice"], deep).unwrap();
        assert_eq!(query, ["expand%5B%5D=customer", "expand%5B%5D=invoice"]);
        let sent = query.join("&");
        let pairs = parse_query(&sent);
        let decoded = decode_query(&pairs, "expand", "/query/expand", Style::DeepObject, Shape::Array, Explode(true));
        assert_eq!(decoded.ok().flatten(), Some(serde_json::json!(["customer", "invoice"])));
    }

    /// An item that holds the character its style splits on would arrive as several: the encoder refuses it.
    #[test]
    fn an_item_with_its_separator_is_refused() {
        use super::{Serialization, Style, encode_cookie, encode_header, encode_query};
        let enc = |style| Serialization { style, explode: false, allow_reserved: false };
        let mut out = vec![];
        assert!(encode_query(&mut out, "city", &["New York", "Paris"], enc(Style::SpaceDelimited)).is_err());
        assert!(encode_query(&mut out, "city", &["a|b", "c"], enc(Style::PipeDelimited)).is_err());
        assert!(encode_header(&["a,b", "c"], Serialization::SIMPLE).is_err());
        assert!(encode_cookie(&mut out, "role", "x; admin=true", enc(Style::Cookie)).is_err());
        assert!(encode_cookie(&mut out, "role", &["a b"], enc(Style::Cookie)).is_err());
        assert!(out.is_empty(), "{out:?}");
        encode_query(&mut out, "city", &["Paris", "Rome"], enc(Style::SpaceDelimited)).unwrap();
        encode_cookie(&mut out, "role", "admin", enc(Style::Cookie)).unwrap();
        encode_cookie(&mut out, "name", "a b", enc(Style::Form)).unwrap();
        assert!(encode_header(&"a,b", Serialization::SIMPLE).is_ok(), "a scalar header may hold a comma");
        assert_eq!(out, ["city=Paris%20Rome", "role=admin", "name=a%20b"]);
    }

    #[test]
    fn keys_keep_the_order_of_their_fields() {
        assert_eq!(super::key_order(&Pair { b: 1, a: 2 }), ["b", "a"]);
        assert_eq!(super::key_order(&5), Vec::<String>::new());
    }

    /// A value that JSON cannot write: refuses to encode.
    struct Unwritable;

    impl serde::Serialize for Unwritable {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("not written"))
        }
    }

    #[derive(serde::Serialize)]
    struct Holder {
        b: Unwritable,
        #[serde(flatten)]
        rest: std::collections::BTreeMap<String, u8>,
    }

    /// The names come without writing the values: a value that does not encode still gives its name, and a
    /// flattened map gives its own after the fields.
    #[test]
    fn keys_come_without_their_values() {
        let holder = Holder { b: Unwritable, rest: [("a".to_owned(), 1)].into() };
        assert_eq!(super::key_order(&holder), ["b", "a"]);
    }

    /// A struct writes its members in the order it declares them, not sorted.
    #[test]
    fn a_struct_header_keeps_its_field_order() {
        use super::{Serialization, encode_header};
        assert_eq!(encode_header(&Pair { b: 1, a: 2 }, Serialization::SIMPLE).unwrap().as_deref(), Some("b,1,a,2"));
    }

    /// `style: cookie` sends the items of a list as they are. `form` percent-encodes them.
    #[test]
    fn only_a_form_cookie_is_percent_encoded() {
        use super::{Serialization, Style, encode_cookie};
        let cookie = |style| {
            let mut out = vec![];
            encode_cookie(&mut out, "c", &["a/b"], Serialization { style, explode: true, allow_reserved: false })
                .unwrap();
            out
        };
        assert_eq!(cookie(Style::Cookie), ["c=a/b"]);
        assert_eq!(cookie(Style::Form), ["c=a%2Fb"]);
    }
}
