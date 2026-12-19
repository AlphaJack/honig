//! `application/x-www-form-urlencoded` bodies.

use serde::Serialize;
use serde::de::value::StrDeserializer;
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, Visitor};
use serde_json::{Map, Value};

use crate::convert::ConvertError;
use crate::json::push_multi;
#[cfg(feature = "xml")]
use crate::media::is_xml_media;
use crate::media::json_type;
use crate::params::{Explode, Pair, QueryMedia, encode_query_value};
use crate::scalar::scalar;
use crate::text::{DecodeError, DecodeSide, utf8_body, utf8_text};
use crate::{
    ClientError, convert::Convert, params::Serialization, params::Shape, params::Style, params::decode_query,
    params::parse_query,
};

/// Returns the text of a form field in its `encoding.contentType`. That is XML elements or JSON or else
/// [`form_scalar`].
#[cfg_attr(not(feature = "xml"), expect(clippy::unnecessary_wraps, reason = "only an XML field can fail"))]
fn form_field_text(v: &Value, media: Option<&str>) -> Result<String, ClientError> {
    match media {
        #[cfg(feature = "xml")]
        Some(m) if is_xml_media(m) => crate::codec::xml::tree::xml_fields(v),
        Some(m) if json_type(m) => Ok(v.to_string()),
        _ => Ok(form_scalar(v)),
    }
}

/// Returns the reverse of [`form_field_text`] on a decoded field (a string or one per repeated key).
fn typed_field(field: &mut Value, media: &str) -> Result<(), String> {
    let read = |s: &str| -> Result<Value, String> {
        match media {
            #[cfg(feature = "xml")]
            xml if is_xml_media(xml) => crate::codec::xml::tree::xml_fields_value(s),
            json if json_type(json) => crate::json::from_slice(s.as_bytes()).map_err(|e| e.to_string()),
            _ => Ok(Value::String(s.to_owned())),
        }
    };
    match field {
        Value::String(s) => *field = read(s)?,
        Value::Array(items) => {
            for item in items.iter_mut() {
                if let Value::String(s) = item {
                    *item = read(s)?;
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => {}
    }
    Ok(())
}

fn form_scalar(v: &Value) -> String {
    match v {
        Value::Object(_) | Value::Array(_) => v.to_string(),
        other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => scalar(other),
    }
}

/// Returns `application/x-www-form-urlencoded`: arrays repeat the key. Nested objects are JSON.
pub fn form_encode<T: Serialize>(v: &T) -> Result<Vec<u8>, ClientError> {
    form_encode_styled(v, &[])
}

/// Returns [`form_encode`] where fields with a `style` encode like query parameters.
/// Fields follow the schema's property order.
/// Errors: the value does not encode.
pub fn form_encode_styled<T: Serialize>(v: &T, styles: &[(&str, Serialization)]) -> Result<Vec<u8>, ClientError> {
    form_encode_with(v, styles, &[])
}

/// Returns [`form_encode_styled`] that writes fields whose `encoding.contentType` is XML or JSON in that syntax.
///
/// 3.2 "Parsing and Serializing": `extra` as `application/xml` and an `id` string as `application/json`.
/// Errors: the value does not encode.
pub fn form_encode_with<T: Serialize>(
    v: &T,
    styles: &[(&str, Serialization)],
    types: &[(&str, &str)],
) -> Result<Vec<u8>, ClientError> {
    let mut parts = vec![];
    // The members in field order, in one pass.
    if let Some(members) = crate::params::members(v)? {
        for (k, x) in &members {
            if let Some((_, enc)) = styles.iter().find(|(n, _)| n == k) {
                encode_query_value(&mut parts, k, x, *enc, &[]);
                continue;
            }
            let media = types.iter().find(|(n, _)| n == k).map(|(_, m)| *m);
            let pair = |v: &Value| {
                let mut s = form_urlencoded::Serializer::new(String::new());
                s.append_pair(k, &form_field_text(v, media)?);
                Ok::<_, ClientError>(s.finish())
            };
            match x {
                Value::Null => {}
                Value::Array(a) => {
                    for v in a {
                        parts.push(pair(v)?);
                    }
                }
                other @ (Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_)) => {
                    parts.push(pair(other)?);
                }
            }
        }
    }
    Ok(parts.join("&").into_bytes())
}

/// Decodes a form body. Styled fields (name, style, shape, explode) decode like query parameters.
/// Errors: the fields do not fit `T`.
pub fn form_decode_styled<T: DeserializeOwned, S: DecodeSide>(
    side: S,
    body: &[u8],
    styles: &[(&'static str, Style, Shape, Explode)],
) -> Result<T, S::Error> {
    form_decode_with(side, body, styles, &[])
}

/// Returns [`form_decode_styled`] that decodes fields whose `encoding.contentType` is XML or JSON in it.
/// Errors: a field is not in its type or the fields do not fit `T`.
pub fn form_decode_with<T: DeserializeOwned, S: DecodeSide>(
    side: S,
    body: &[u8],
    styles: &[(&'static str, Style, Shape, Explode)],
    types: &[(&str, &str)],
) -> Result<T, S::Error> {
    let fields = form_fields(body, styles, types).map_err(|e| side.fail(e))?;
    T::deserialize(Convert(Value::Object(fields))).map_err(|e| {
        // Tracking the pointer allocates per key. So only a body that fails is decoded again with tracking to say
        // where.
        let pointer = form_fields(body, styles, types)
            .ok()
            .and_then(|fields| crate::path::deserialize::<_, T>(Convert(Value::Object(fields))).err())
            .map(|(pointer, _)| pointer)
            .unwrap_or_default();
        side.fail(DecodeError::invalid(body, e).at(pointer))
    })
}

/// Returns the fields of a form body as an object: styled fields decode like query parameters, typed ones in their
/// media type. Errors: a styled field or a typed one does not decode.
fn form_fields(
    body: &[u8],
    styles: &[(&'static str, Style, Shape, Explode)],
    types: &[(&str, &str)],
) -> Result<Map<String, Value>, DecodeError> {
    let text = utf8_body(body)?;
    let pairs = parse_query(text);
    let mut o = Map::new();
    for (name, style, shape, explode) in styles {
        if let Some(v) =
            decode_query(&pairs, name, "", *style, *shape, *explode).map_err(|e| field_err(body, name, &e))?
        {
            o.insert((*name).to_owned(), v);
        }
    }
    let styled =
        |k: &str| styles.iter().any(|(n, ..)| k == *n || k.strip_prefix(*n).is_some_and(|r| r.starts_with('[')));
    for (k, v, _) in pairs {
        if !styled(&k) {
            push_multi(&mut o, k.into_owned(), Value::String(v.into_owned()));
        }
    }
    for (prop, media) in types {
        if let Some(field) = o.get_mut(*prop) {
            typed_field(field, media).map_err(|e| DecodeError::malformed(body, e))?;
        }
    }
    Ok(o)
}

/// Returns the error of the form field `name` that does not decode: it is at `/name` in the body.
fn field_err(body: &[u8], name: &str, e: &crate::Rejection) -> DecodeError {
    let message = e.violations().first().map_or_else(|| e.to_string(), |v| v.message.clone());
    DecodeError::invalid(body, message).at(format!("/{name}"))
}

/// Decodes an `application/x-www-form-urlencoded` body.
pub fn form_decode<T: DeserializeOwned, S: DecodeSide>(side: S, body: &[u8]) -> Result<T, S::Error> {
    let text = utf8_text(side, body)?;
    T::deserialize(Form(sorted_pairs(text))).map_err(|e| {
        // Read again with tracking only once it failed, to say where: tracking allocates per key.
        let pointer = crate::path::deserialize::<_, T>(Form(sorted_pairs(text)))
            .err()
            .map(|(pointer, _)| pointer)
            .unwrap_or_default();
        side.fail(DecodeError::invalid(body, e).at(pointer))
    })
}

/// Returns the fields of a form sorted by name, so a repeated field's values are next to each other. The sort is
/// stable. So a repeated field keeps its values in order.
fn sorted_pairs(text: &str) -> Vec<Pair<'_>> {
    let mut pairs = parse_query(text);
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs
}

/// The fields of a form sorted by name and decoded as their object. A field once is its text. A repeated one is the
/// list of its texts. Each goes through [`Convert`] as a `Value` would but without the object or its keys.
struct Form<'a>(Vec<Pair<'a>>);

impl Form<'_> {
    /// Returns the object of the fields for a type that decodes the form as something else than an object.
    fn object(self) -> Convert {
        let mut o = Map::new();
        for (k, v, _) in self.0 {
            push_multi(&mut o, k.into_owned(), Value::String(v.into_owned()));
        }
        Convert(Value::Object(o))
    }
}

impl<'de> Deserializer<'de> for Form<'_> {
    type Error = ConvertError;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        self.deserialize_map(v)
    }

    fn deserialize_map<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_map(Fields { pairs: self.0.into_iter().peekable(), value: None })
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, ConvertError> {
        self.deserialize_map(v)
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        v.visit_newtype_struct(self)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, ConvertError> {
        v.visit_unit()
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, v: V) -> Result<V::Value, ConvertError> {
        self.object().deserialize_unit_struct(name, v)
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, v: V) -> Result<V::Value, ConvertError> {
        self.object().deserialize_tuple(len, v)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        len: usize,
        v: V,
    ) -> Result<V::Value, ConvertError> {
        self.object().deserialize_tuple_struct(name, len, v)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, ConvertError> {
        self.object().deserialize_enum(name, variants, v)
    }

    deserialize_through!(
        |this, v| this.object(), v;
        deserialize_bool,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_unit,
        deserialize_seq,
        deserialize_identifier
    );
}

/// The fields of a form one name at a time. The run of pairs with that name is its value.
struct Fields<'a> {
    pairs: std::iter::Peekable<std::vec::IntoIter<Pair<'a>>>,
    value: Option<Value>,
}

impl<'de> MapAccess<'de> for Fields<'_> {
    type Error = ConvertError;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, ConvertError> {
        let Some((name, first, _)) = self.pairs.next() else { return Ok(None) };
        let mut more = vec![];
        while let Some((_, v, _)) = self.pairs.next_if(|(k, _, _)| *k == name) {
            more.push(Value::String(v.into_owned()));
        }
        let first = Value::String(first.into_owned());
        self.value = Some(if more.is_empty() {
            first
        } else {
            more.insert(0, first);
            Value::Array(more)
        });
        seed.deserialize(StrDeserializer::<ConvertError>::new(&name)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, ConvertError> {
        seed.deserialize(Convert(self.value.take().unwrap_or(Value::Null)))
    }
}

/// Encodes a whole query string from one value (3.2 `in: querystring`).
pub fn encode_querystring(out: &mut Vec<String>, v: &Value, media: QueryMedia) {
    match (media, v) {
        (_, Value::Null) => {}
        // The same bytes as an `application/x-www-form-urlencoded` body. An object
        // property is JSON (the default `contentType` of the Encoding Object). It is
        // never exploded into bare `key=value` pairs that lose the name of the property.
        (QueryMedia::Form, _) => {
            if v.is_object()
                && let Ok(body) = form_encode(v)
                && !body.is_empty()
            {
                out.push(String::from_utf8_lossy(&body).into_owned());
            }
        }
        (QueryMedia::Text, Value::String(s)) => {
            if !s.is_empty() {
                out.push(crate::params::query_string(s));
            }
        }
        (QueryMedia::AsIs, Value::String(s)) => {
            if !s.is_empty() {
                out.push(crate::params::percent_encode(s, false));
            }
        }
        (QueryMedia::Json | QueryMedia::Text | QueryMedia::AsIs, _) => {
            out.push(crate::params::percent_encode(&v.to_string(), false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A form writes the fields in their order, a list as one pair per item, and leaves out a `None`. A value that does
    /// not encode is an error, not an empty form.
    #[test]
    fn a_form_writes_its_fields_in_order() {
        #[derive(serde::Serialize)]
        struct F {
            zeta: u8,
            alpha: Vec<&'static str>,
            gone: Option<u8>,
            nested: Value,
        }
        #[derive(serde::Serialize)]
        struct N {
            x: f64,
        }
        let f = F { zeta: 1, alpha: vec!["a b", "c"], gone: None, nested: serde_json::json!({"k": 1}) };
        let body = String::from_utf8(form_encode(&f).unwrap()).unwrap();
        assert_eq!(body, "zeta=1&alpha=a+b&alpha=c&nested=%7B%22k%22%3A1%7D");
        assert!(form_encode(&N { x: f64::NAN }).is_err());
    }

    /// The object of the fields of a form body, decoded by its own path.
    fn through_object<T: DeserializeOwned>(body: &[u8]) -> Result<T, String> {
        let text = utf8_text(None, body).map_err(|e| e.to_string())?;
        let mut o = Map::new();
        for (k, v, _) in parse_query(text) {
            push_multi(&mut o, k.into_owned(), Value::String(v.into_owned()));
        }
        T::deserialize(Convert(Value::Object(o))).map_err(|e| e.to_string())
    }

    #[test]
    fn fields_read_as_the_object_of_them_did() {
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Order {
            id: i64,
            tags: Vec<String>,
            note: Option<String>,
            done: bool,
        }
        let body = b"tags=b&id=7&done=true&tags=a&note=fragile%2C+keep+upright";
        let order: Order = form_decode(Some(200), body).unwrap();
        assert_eq!(order.tags, ["b", "a"], "a repeated field keeps its order");
        assert_eq!(Ok(order), through_object::<Order>(body));
        let fields: std::collections::BTreeMap<String, String> = form_decode(Some(200), b"b=2&a=1&c=%20").unwrap();
        assert_eq!(Ok(fields), through_object(b"b=2&a=1&c=%20"));
        let one: Order = form_decode(Some(200), b"id=1&tags=x&done=false").unwrap();
        assert_eq!(one.tags, ["x"], "one value where a list is expected is a list of one");
        assert!(form_decode::<Order, _>(Some(200), b"id=x&tags=a&done=true").is_err());
        assert!(through_object::<Order>(b"id=x&tags=a&done=true").is_err());
    }

    /// 3.2 "Parsing and Serializing": `extra` is `application/xml` in the form. `code` is a string that looks like a
    /// number. The request body of the spec decodes to its data form. The data form encodes back to it.
    #[cfg(feature = "xml")]
    #[test]
    fn a_form_field_travels_in_its_encoding_content_type() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Extra {
            info: String,
        }
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct FormData {
            code: String,
            count: i64,
            extra: Extra,
        }
        let types = [("extra", "application/xml")];
        let spec = b"code=1234&count=42&extra=%3Cinfo%3Eabc%3C/info%3E";
        let data: FormData = form_decode_with(Some(200), spec, &[], &types).unwrap();
        let want = FormData { code: "1234".into(), count: 42, extra: Extra { info: "abc".into() } };
        assert_eq!(data, want);
        let body = form_encode_with(&data, &[], &types).unwrap();
        assert_eq!(String::from_utf8_lossy(&body), "code=1234&count=42&extra=%3Cinfo%3Eabc%3C%2Finfo%3E");
        assert_eq!(form_decode_with::<FormData, _>(Some(200), &body, &[], &types).unwrap(), want);
    }

    #[test]
    fn a_json_form_field_is_a_quoted_json_string() {
        let id = [("id", "application/json")];
        let json = form_encode_with(&serde_json::json!({"id": "f81d4fae"}), &[], &id).unwrap();
        assert_eq!(String::from_utf8_lossy(&json), "id=%22f81d4fae%22");
    }

    /// The learn.openapis.org `querystring` example: a form query string with a
    /// free-form object property keeps the property's name.
    /// A text query string is the query: `&`, `=` and an escape stay, what a query cannot hold is escaped, and the
    /// server gets it as it arrived.
    #[test]
    fn a_text_querystring_is_the_query() {
        let sent = |s: &str| {
            let mut out = vec![];
            encode_querystring(&mut out, &Value::from(s), QueryMedia::Text);
            out.join("&")
        };
        let wire = sent("expand[0]=customer&expand[1]=invoice");
        assert_eq!(wire, "expand%5B0%5D=customer&expand%5B1%5D=invoice");
        assert_eq!(sent("q=a b#c&rate=50%25&off=100%"), "q=a%20b%23c&rate=50%25&off=100%25");
        assert_eq!(sent("city=Zürich"), "city=Z%C3%BCrich");
        let got = crate::params::decode_querystring(&wire, "/querystring/q", QueryMedia::Text);
        assert_eq!(got, Ok(Some(Value::from(wire))));
    }

    #[test]
    fn a_form_querystring_keeps_object_properties_by_name() {
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Advanced {
            filters: Option<Map<String, Value>>,
            sorting: Option<Vec<String>>,
        }
        let v = serde_json::json!({"filters": {"k": "v"}, "sorting": ["a", "b"]});
        let mut out = vec![];
        encode_querystring(&mut out, &v, QueryMedia::Form);
        let raw = out.join("&");
        assert_eq!(raw, "filters=%7B%22k%22%3A%22v%22%7D&sorting=a&sorting=b");
        let back: Advanced = serde::Deserialize::deserialize(Convert(
            crate::params::decode_querystring(&raw, "/querystring/q", QueryMedia::Form).unwrap().unwrap(),
        ))
        .unwrap();
        assert_eq!(
            back,
            Advanced { filters: v["filters"].as_object().cloned(), sorting: Some(vec!["a".into(), "b".into()]) }
        );
    }

    /// A field whose `encoding.contentType` is JSON is decoded as JSON. A text field stays text.
    #[test]
    fn a_json_field_is_read_as_json() {
        let styles = [
            ("meta", Style::Form, Shape::Primitive, Explode(true)),
            ("note", Style::Form, Shape::Primitive, Explode(true)),
        ];
        let types = [("meta", "application/json"), ("note", "text/plain")];
        let got: Value = form_decode_with(None, b"meta=%7B%22a%22%3A1%7D&note=%7B%7D", &styles, &types).unwrap();
        assert_eq!(got, serde_json::json!({"meta": {"a": 1}, "note": "{}"}));
    }

    /// A `deepObject` field sends an array of objects with indexes and an array of scalars with empty brackets, at any
    /// depth, and decodes both back.
    #[test]
    fn a_deep_object_field_sends_arrays_in_brackets() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Order {
            lines: Vec<Line>,
            shipping: Shipping,
        }
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Line {
            quantity: u32,
            sku: String,
        }
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Shipping {
            countries: Vec<String>,
        }
        let deep = Serialization { style: Style::DeepObject, explode: true, allow_reserved: false };
        let order = Order {
            lines: vec![Line { quantity: 1, sku: "JAR-250".into() }, Line { quantity: 2, sku: "JAR-500".into() }],
            shipping: Shipping { countries: vec!["DE".into(), "FR".into()] },
        };
        let body = form_encode_styled(&order, &[("lines", deep), ("shipping", deep)]).unwrap();
        assert_eq!(
            String::from_utf8(body.clone()).unwrap(),
            "lines%5B0%5D%5Bquantity%5D=1&lines%5B0%5D%5Bsku%5D=JAR-250&lines%5B1%5D%5Bquantity%5D=2\
             &lines%5B1%5D%5Bsku%5D=JAR-500&shipping%5Bcountries%5D%5B%5D=DE&shipping%5Bcountries%5D%5B%5D=FR"
        );
        let styles = [
            ("lines", Style::DeepObject, Shape::Array, Explode(true)),
            ("shipping", Style::DeepObject, Shape::Object, Explode(true)),
        ];
        let decoded: Order = form_decode_styled(None, &body, &styles).unwrap();
        assert_eq!(decoded, order);
    }

    /// A field of a media type that is not JSON is its plain text, not a JSON string.
    #[test]
    fn a_text_field_is_not_json() {
        assert_eq!(form_field_text(&serde_json::json!("a"), Some("text/plain")).unwrap(), "a");
        assert_eq!(form_field_text(&serde_json::json!("a"), Some("application/json")).unwrap(), "\"a\"");
    }
}
