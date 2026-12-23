//! Every path that Honig follows through a body or a header. Each is a function from a size to the work it times:
//! JSON, XML, multipart, form and percent encoding, cookies, streams, queries and `uniqueItems`. `codecs` times them
//! and `scaling` counts how their cost grows.

use honig::__private::InstanceLocation;
use honig::__private::Violation;
use honig::Blob;
use honig::Body;
use honig::ByteStream;
use honig::Bytes;
use honig::Rejection;
use honig::http::StatusCode;
#[cfg(feature = "websocket")]
use honig::websocket::{Message, accept_key, decode_correlated, encode_correlated};
use std::collections::BTreeMap;
use std::hint::black_box;

use __private::{Placement, XmlField, XmlNode, XmlShape};
use honig::__private;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use bench_support::{Path, Work, built};

const BOUNDARY: &str = "boundary-7d1a2c";
/// Text with every class that a codec treats apart: unreserved, reserved, space, markup and non-ASCII.
const MIXED: &str = "fragile & <keep> \"upright\"; 50% off=yes/no \u{fc}n\u{ef}c\u{f6}d\u{e9} ";
/// How a streamed body arrives: 1 KiB at a time as a network delivers it.
const PIECE: usize = 1 << 10;

fn raw(size: usize) -> Vec<u8> {
    (0..size).map(|i| u8::try_from(i * 31 % 251).unwrap_or(0)).collect::<Vec<_>>()
}

/// `MIXED` repeated to about `size` bytes.
fn mixed(size: usize) -> String {
    MIXED.repeat(size.div_ceil(MIXED.len()))
}

const fn field(wire: &'static str, placement: Placement, child: Option<fn() -> &'static XmlNode>) -> XmlField<XmlNode> {
    XmlField { placement, required: true, child, ..XmlField::new(wire) }
}

#[derive(Serialize, Deserialize)]
struct Line {
    sku: String,
    qty: u32,
    price: f64,
    note: String,
}

#[derive(Serialize, Deserialize)]
struct Order {
    id: u64,
    customer: String,
    line: Vec<Line>,
}

/// A form with an object in one field, which travels as JSON.
#[derive(Serialize, Deserialize)]
struct Cart {
    order: Order,
}

static LINE: XmlNode = XmlNode {
    name: "line",
    namespace: "",
    prefix: "",
    fields: &[
        field("sku", Placement::Attribute, None),
        field("qty", Placement::Element, None),
        field("price", Placement::Element, None),
        field("note", Placement::Element, None),
    ],
};

static ORDER: XmlNode = XmlNode {
    name: "order",
    namespace: "",
    prefix: "",
    fields: &[
        field("id", Placement::Element, None),
        field("customer", Placement::Element, None),
        field("line", Placement::List, Some(|| &LINE)),
    ],
};

/// The lines of an order as a body of their own: a list inside its root element.
static LINES: XmlNode = XmlNode {
    name: "lines",
    namespace: "",
    prefix: "",
    fields: &[XmlField {
        name: "line",
        item: "line",
        required: true,
        ..field("value", Placement::List, Some(|| &LINE))
    }],
};

impl XmlShape for Order {
    fn xml() -> &'static XmlNode {
        &ORDER
    }
}

/// The bytes of one unknown element `<u00000000/>`.
const UNKNOWN_BYTES: usize = 13;

fn order(size: usize) -> Order {
    let line = |i: usize| Line { sku: format!("SKU-{i:08}"), qty: 3, price: 19.99, note: MIXED.to_owned() };
    let per_line =
        __private::xml_encode(&Order { id: 7, customer: "ACME".into(), line: vec![line(0)] }).map_or(1, |b| b.len());
    Order { id: 7, customer: "ACME & sons".into(), line: (0..size / per_line).map(line).collect() }
}

#[derive(Serialize, Deserialize)]
struct Upload {
    file: __private::Binary,
    note: String,
}

fn upload(size: usize) -> Upload {
    let mut file = __private::Binary::from(raw(size));
    file.filename = Some("f.bin".into());
    file.media_type = Some("application/octet-stream".into());
    Upload { file, note: MIXED.to_owned() }
}

/// A form as another client sends it with a boundary of its own, a file part and a text part.
fn foreign_form(size: usize) -> (String, Vec<u8>) {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"f.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend(raw(size));
    body.extend(format!("\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\n{MIXED}").bytes());
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

#[derive(Deserialize)]
struct Attachment {
    #[expect(dead_code, reason = "decoded to be measured")]
    file: __private::Binary,
}

#[derive(Deserialize)]
struct Note {
    #[expect(dead_code, reason = "decoded to be measured")]
    note: String,
}

/// A form of one part: its headers after `Content-Disposition`, then `body`.
fn one_part(headers: &str, body: &[u8]) -> (String, Bytes) {
    let mut form = format!("--{BOUNDARY}\r\n{headers}\r\n\r\n").into_bytes();
    form.extend_from_slice(body);
    form.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), Bytes::from(form))
}

/// Decodes `form` as a `T` once, so a form that fails is a bench bug and not a timed error, then times decoding it.
fn decode_form<T: serde::de::DeserializeOwned + 'static>((content_type, body): (String, Bytes)) -> (usize, Work) {
    built(__private::multipart_decode::<T, _>(None, &content_type, body.clone()));
    (body.len(), on((content_type, body), |(ct, b)| __private::multipart_decode::<T, _>(None, ct, b.clone())))
}

/// `text` in quoted-printable: non-ASCII and `=` escaped, lines of at most 76 with soft breaks.
fn quoted_printable(text: &str) -> Vec<u8> {
    let mut encoded = Vec::new();
    let mut column = 0;
    for byte in text.bytes() {
        let escaped = byte >= 0x80 || byte == b'=';
        let width = if escaped { 3 } else { 1 };
        if column + width > 75 {
            encoded.extend_from_slice(b"=\r\n");
            column = 0;
        }
        if escaped {
            encoded.extend(format!("={byte:02X}").into_bytes());
        } else {
            encoded.push(byte);
        }
        column += width;
    }
    encoded
}

/// Form fields of about `size` bytes in all.
fn fields(size: usize) -> BTreeMap<String, String> {
    (0..size.div_ceil(MIXED.len() + 8)).map(|i| (format!("f{i:06}"), MIXED.to_owned())).collect()
}

/// A `Cookie` header of about `size` bytes and the name of its last cookie.
fn cookies(size: usize) -> (String, String) {
    let count = size.div_ceil(24);
    let pairs: Vec<String> = (0..count).map(|i| format!("c{i:06}=v%20{i:08}")).collect();
    (pairs.join("; "), format!("c{:06}", count - 1))
}

/// About `size` bytes of small JSON items.
fn items(size: usize) -> Vec<Value> {
    let item = serde_json::json!({"id": 1, "note": MIXED});
    let count = size.div_ceil(item.to_string().len());
    vec![item; count]
}

/// A `Link` header's model of about `size` bytes: one context with many `next` links.
fn links(size: usize) -> Value {
    let next: Vec<Value> =
        (0..size.div_ceil(32)).map(|i| serde_json::json!({"href": format!("/products?page={i}")})).collect::<Vec<_>>();
    serde_json::json!({"linkset": [{"anchor": "https://shop.example.com/products", "next": next}]})
}

/// About how many bytes of path one route adds: `/r00000123`.
const ROUTE_BYTES: usize = 10;

/// A trie of `count` literal routes from `/r00000000` up and the path of its last one.
fn routes(count: usize) -> (Vec<__private::Node>, String) {
    let names: Vec<&'static str> =
        (0..count).map(|i| &*Box::leak(format!("r{i:08}").into_boxed_str())).collect::<Vec<_>>();
    let children: Vec<(&'static str, u32)> =
        names.iter().enumerate().map(|(i, n)| (*n, u32::try_from(i + 1).unwrap_or(u32::MAX))).collect();
    let none = __private::Node::NONE;
    let mut nodes = vec![__private::node(Box::leak(children.into_boxed_slice()), &[], none, none)];
    nodes.extend((0..count).map(|i| __private::node(&[], &[], none, u32::try_from(i).unwrap_or(none))));
    (nodes, format!("/{}", names.last().copied().unwrap_or_default()))
}

/// The item of an event as generated code declares it. It is a struct decoded straight from its JSON text.
#[derive(Serialize, Deserialize)]
struct Item {
    id: u32,
    note: String,
}

/// Reads every item of `body` as a stream.
fn stream(body: &[u8], framing: __private::Framing) -> usize {
    let pieces: Vec<_> = body.chunks(PIECE).map(|p| Ok(Bytes::copy_from_slice(p))).collect();
    let pieces = ByteStream::chunks(futures_util::stream::iter(pieces), None);
    let mut items = __private::ItemStream::<Value>::new(None, pieces, framing);
    let mut n = 0;
    while let Some(Ok(_)) = __private::block_on(futures_util::StreamExt::next(&mut items)) {
        n += 1;
    }
    n
}

/// A struct of `n` fields, `f00000000` and on, each `1`, with its shape.
struct Wide {
    names: Vec<&'static str>,
    node: &'static XmlNode,
}

impl Wide {
    fn of(n: usize) -> Self {
        Self::placed(n, |_| Placement::Element)
    }

    /// `n` fields: elements, then as many attributes.
    fn late(n: usize) -> Self {
        Self::placed(n, |i| if i < n / 2 { Placement::Element } else { Placement::Attribute })
    }

    fn placed(n: usize, placement: impl Fn(usize) -> Placement) -> Self {
        let names: Vec<&'static str> = (0..n).map(|i| &*Box::leak(format!("f{i:08}").into_boxed_str())).collect();
        let fields = names.iter().enumerate().map(|(i, name)| field(name, placement(i), None)).collect::<Vec<_>>();
        let node = Box::leak(Box::new(XmlNode { name: "wide", namespace: "", prefix: "", fields: fields.leak() }));
        Self { names, node }
    }

    fn encode(&self) -> Result<Vec<u8>, honig::ClientError> {
        WIDE.set(Some(self.node));
        __private::xml_encode(self)
    }

    /// Decodes `body` in the shape of this struct.
    fn decode(&self, body: &[u8]) -> Result<WideRead, honig::ClientError> {
        WIDE.set(Some(self.node));
        __private::xml_decode(None, body)
    }
}

/// A [`Wide`] decoded: its members counted.
struct WideRead(usize);

impl XmlShape for WideRead {
    fn xml() -> &'static XmlNode {
        Wide::xml()
    }
}

impl<'de> Deserialize<'de> for WideRead {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Members;
        impl<'de> serde::de::Visitor<'de> for Members {
            type Value = WideRead;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<WideRead, A::Error> {
                let mut n = 0;
                while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {
                    n += 1;
                }
                Ok(WideRead(n))
            }
        }
        d.deserialize_map(Members)
    }
}

thread_local! {
    /// The shape of the [`Wide`] being encoded: its fields depend on the size.
    static WIDE: std::cell::Cell<Option<&'static XmlNode>> = const { std::cell::Cell::new(None) };
}

impl XmlShape for Wide {
    fn xml() -> &'static XmlNode {
        WIDE.get().unwrap_or(&LINE)
    }
}

impl Serialize for Wide {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut fields = s.serialize_struct("wide", self.names.len())?;
        for name in &self.names {
            fields.serialize_field(name, &1_u8)?;
        }
        fields.end()
    }
}

/// Runs `f` on `input` each time where the optimizer cannot see it.
fn on<I: 'static, R>(input: I, f: impl Fn(&I) -> R + 'static) -> Work {
    Box::new(move || {
        black_box(f(black_box(&input)));
    })
}

/// About `size` bytes of `X-Tag` lines, all of one name: a client may send any number of them.
fn tag_lines(size: usize) -> http::HeaderMap {
    let mut headers = http::HeaderMap::new();
    for i in 0..size.div_ceil(16) {
        headers.append("x-tag", built(http::HeaderValue::from_str(&format!("t{i:08},a"))));
    }
    headers
}

/// A media type with about `size` bytes of parameters.
fn long_media(size: usize) -> String {
    let params: String = (0..size.div_ceil(12)).map(|i| format!("; p{i:06}=v")).collect();
    format!("application/json{params}")
}

/// A `{}` response whose `Content-Type` has about `size` bytes of parameters.
fn long_media_response(size: usize) -> honig::Response {
    let mut resp = __private::new_response(StatusCode::OK);
    let media = built(http::HeaderValue::from_str(&long_media(size)));
    resp.headers_mut().insert(http::header::CONTENT_TYPE, media);
    *resp.body_mut() = Body::from(b"{}".to_vec());
    resp
}

/// The longest target that `http::Uri` parses, with room for the path before the query.
const URI_MAX: usize = (1 << 16) - (1 << 10);

/// About `size` bytes of `name=value` pairs.
fn long_query(size: usize) -> String {
    (0..size.div_ceil(16)).map(|i| format!("k{i:08}=v{i:04}")).collect::<Vec<_>>().join("&")
}

/// About `size` bytes of comma-separated items.
fn long_list(size: usize) -> String {
    (0..size.div_ceil(10)).map(|i| format!("i{i:08}")).collect::<Vec<_>>().join(",")
}

/// About `size` bytes of digits with a point: a decimal as a client may send it.
fn long_decimal(size: usize) -> String {
    format!("1{}.{}", "0".repeat(size / 2), "5".repeat(size / 2))
}

/// A JSON object of about `size` bytes, its names `x-00000000` and up.
fn named_object(size: usize) -> String {
    let members: Vec<String> = (0..size.div_ceil(18)).map(|i| format!("\"x-{i:08}\":\"v\"")).collect();
    format!("{{{}}}", members.join(","))
}

/// The violations of a check, where generated code collects them.
fn violations() -> Vec<Violation> {
    Vec::new()
}

#[cfg(feature = "pattern")]
static LETTERS: __private::Pattern = __private::Pattern::new("^a+$");

/// An API key in the query: what `check_auth` looks for among the pairs.
static KEY_IN_QUERY: &[&[__private::Requirement]] =
    &[&[(__private::Scheme::ApiKey("key", __private::KeyIn::Query, "key"), &[])]];

pub(crate) const PATHS: &[Path] = &[
    Path {
        name: "json_decode",
        prepare: |size| {
            let body = built(__private::json_encode(&order(size)));
            (body.len(), on(body, |b| __private::json_decode::<Order, _>(None, b)))
        },
    },
    Path {
        name: "decode_str",
        prepare: |size| {
            // A string enum or a date-time decoded from a long string: the text is lent to its parser.
            let body = built(__private::json_encode(&mixed(size)));
            let decode = |b: &Vec<u8>| {
                __private::decode_str(&mut serde_json::Deserializer::from_slice(b), |s| Ok::<_, String>(s.len()))
            };
            (body.len(), on(body, decode))
        },
    },
    Path {
        name: "json_encode_extra",
        prepare: |size| {
            // The extra map of a generated struct: each key is checked against the keys written before it.
            let extra: BTreeMap<String, u32> = (0..size / UNKNOWN_BYTES).map(|i| (format!("k{i:08}"), 1)).collect();
            let encode = |m: &BTreeMap<String, u32>| {
                let mut out = Vec::new();
                m.serialize(__private::UniqueKeys(&mut serde_json::Serializer::new(&mut out))).ok();
                out
            };
            (size, on(extra, encode))
        },
    },
    Path {
        name: "json_encode",
        prepare: |size| {
            let order = order(size);
            (built(__private::json_encode(&order)).len(), on(order, __private::json_encode))
        },
    },
    Path {
        name: "xml_decode",
        prepare: |size| {
            let body = built(__private::xml_encode(&order(size)));
            (body.len(), on(body, |b| __private::xml_decode::<Order, _>(None, b)))
        },
    },
    Path {
        name: "xml_decode_root",
        prepare: |size| {
            let body = built(__private::xml_encode_root(&order(size).line, &LINES));
            (body.len(), on(body, |b| __private::xml_decode_root::<Vec<Line>, _>(None, b, &LINES)))
        },
    },
    Path {
        name: "xml_decode_repeated",
        prepare: |size| {
            // Unknown elements, then the field `id` again and again: a decoder that looks for an earlier `id` among
            // the children so far is quadratic.
            let half = size / UNKNOWN_BYTES / 2;
            let body = ["<order>", &"<u/>".repeat(half), &"<id>1</id>".repeat(half), "</order>"].concat().into_bytes();
            (body.len(), on(body, |b| __private::xml_decode::<Order, _>(None, b)))
        },
    },
    Path {
        name: "xml_decode_unknown",
        prepare: |size| {
            // Elements that the shape does not list, each of its own name: a decoder that compares each with the
            // ones before it is quadratic.
            let order = String::from_utf8(built(__private::xml_encode(&order(0)))).unwrap_or_default();
            let unknown: String = (0..size / UNKNOWN_BYTES).map(|i| format!("<u{i:08}/>")).collect();
            let body = order.replacen("</order>", &format!("{unknown}</order>"), 1).into_bytes();
            (body.len(), on(body, |b| __private::xml_decode::<Order, _>(None, b)))
        },
    },
    Path {
        name: "xml_decode_wide",
        prepare: |size| {
            // One element of many fields in the order of its shape: a decoder that looks each child up among the
            // fields, or each field among the children, is quadratic.
            let wide = Wide::of(size / UNKNOWN_BYTES);
            let body = built(wide.encode());
            (body.len(), on((wide, body), |(wide, body)| wide.decode(body).map(|read| read.0)))
        },
    },
    Path {
        name: "xml_decode_wide_tree",
        prepare: |size| {
            // As `xml_decode_wide` with the first field again at the end: the stream gives up and the tree decodes it.
            let wide = Wide::of(size / UNKNOWN_BYTES);
            let mut body = built(wide.encode());
            let end = body.len().saturating_sub(b"</wide>".len());
            body.splice(end..end, b"<f00000000>1</f00000000>".iter().copied());
            (body.len(), on((wide, body), |(wide, body)| wide.decode(body).map(|read| read.0)))
        },
    },
    Path {
        name: "xml_encode",
        prepare: |size| {
            let order = order(size);
            (built(__private::xml_encode(&order)).len(), on(order, __private::xml_encode))
        },
    },
    Path {
        name: "xml_encode_wide",
        prepare: |size| {
            // One element of many fields, all in the order of its shape: an encoder that looks each one up from the
            // start of the shape is quadratic.
            let wide = Wide::of(size / UNKNOWN_BYTES);
            (built(wide.encode()).len(), on(wide, Wide::encode))
        },
    },
    Path {
        name: "xml_encode_late",
        prepare: |size| {
            // Attributes that the shape declares after its elements: an encoder that moves each into the start tag
            // behind the elements written so far is quadratic.
            let wide = Wide::late(size / UNKNOWN_BYTES);
            (built(wide.encode()).len(), on(wide, Wide::encode))
        },
    },
    Path {
        name: "multipart_decode",
        prepare: |size| {
            let (content_type, body) = built(__private::multipart_encode(&upload(size), &[]));
            let body = Bytes::from(body);
            (
                body.len(),
                on((content_type, body), |(ct, b)| __private::multipart_decode::<Upload, _>(None, ct, b.clone())),
            )
        },
    },
    Path {
        name: "multipart_decode_foreign",
        prepare: |size| {
            let (content_type, body) = foreign_form(size);
            let body = Bytes::from(body);
            (
                body.len(),
                on((content_type, body), |(ct, b)| __private::multipart_decode::<Upload, _>(None, ct, b.clone())),
            )
        },
    },
    Path {
        name: "multipart_text_decode",
        prepare: |size| {
            let headers = "Content-Disposition: form-data; name=\"note\"\r\nContent-Type: text/plain";
            decode_form::<Note>(one_part(headers, mixed(size).as_bytes()))
        },
    },
    Path {
        name: "multipart_base64_decode",
        prepare: |size| {
            let text = __private::base64(&raw(size));
            let lines: Vec<_> = text.as_bytes().chunks(76).collect();
            let headers = "Content-Disposition: form-data; name=\"file\"; filename=\"f.bin\"\r\n\
                           Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64";
            decode_form::<Attachment>(one_part(headers, &lines.join(&b"\r\n"[..])))
        },
    },
    Path {
        name: "multipart_quoted_printable_decode",
        prepare: |size| {
            let headers = "Content-Disposition: form-data; name=\"note\"\r\n\
                           Content-Type: text/plain\r\nContent-Transfer-Encoding: quoted-printable";
            decode_form::<Note>(one_part(headers, &quoted_printable(&mixed(size))))
        },
    },
    Path {
        name: "multipart_encode",
        prepare: |size| (size, on(upload(size), |u| __private::multipart_encode(u, &[]))),
    },
    Path {
        name: "form_decode",
        prepare: |size| {
            let body = built(__private::form_encode(&fields(size)));
            (body.len(), on(body, |b| __private::form_decode::<Value, _>(None, b)))
        },
    },
    Path {
        name: "form_decode_json",
        prepare: |size| {
            let body = built(__private::form_encode(&Cart { order: order(size) }));
            (body.len(), on(body, |b| __private::form_decode::<Cart, _>(None, b)))
        },
    },
    Path { name: "form_encode", prepare: |size| (size, on(fields(size), __private::form_encode)) },
    Path {
        name: "pct_encode",
        prepare: |size| {
            let text = mixed(size);
            (text.len(), on(text, |t| __private::percent_encode(t, false)))
        },
    },
    Path {
        name: "pct_decode",
        prepare: |size| {
            let text = __private::percent_encode(&mixed(size), false);
            (text.len(), on(text, |t| __private::pct_decode(t)))
        },
    },
    Path {
        name: "cookie_parse",
        prepare: |size| {
            let (header, _) = cookies(size);
            (header.len(), on(header, |h| __private::parse_cookies(h)))
        },
    },
    Path {
        name: "cookie_lookup",
        prepare: |size| {
            let (header, last) = cookies(size);
            (
                header.len(),
                on((header, last), |(h, last)| {
                    __private::cookie_text(Some(h.as_str()), last, "/cookie/c", __private::Style::Form)
                        .map(|c| c.map(|c| c.len()))
                }),
            )
        },
    },
    Path {
        name: "jsonl_decode",
        prepare: |size| {
            let body = built(__private::jsonl_encode(&items(size)));
            (body.len(), on(body, |b| __private::jsonl_decode::<Value, _>(None, b)))
        },
    },
    Path {
        name: "jsonl_decode_typed",
        prepare: |size| {
            let body = built(__private::jsonl_encode(&items(size)));
            (body.len(), on(body, |b| __private::jsonl_decode::<Item, _>(None, b)))
        },
    },
    Path { name: "sse_encode", prepare: |size| (size, on(items(size), |i| __private::sse_encode(i))) },
    Path {
        name: "sse_decode",
        prepare: |size| {
            let body = built(__private::sse_encode(&items(size)));
            (body.len(), on(body, |b| __private::sse_decode::<Value, _>(None, b)))
        },
    },
    Path {
        name: "sse_decode_typed",
        prepare: |size| {
            let body = built(__private::sse_encode(&items(size)));
            (body.len(), on(body, |b| __private::sse_decode::<Item, _>(None, b)))
        },
    },
    Path {
        name: "sse_decode_text",
        prepare: |size| {
            let body = built(__private::sse_encode(&vec![MIXED; size.div_ceil(MIXED.len())]));
            (body.len(), on(body, |b| __private::sse_decode::<String, _>(None, b)))
        },
    },
    Path {
        name: "jsonl_stream",
        prepare: |size| {
            let body = built(__private::jsonl_encode(&items(size)));
            (body.len(), on(body, |b| stream(b, __private::Framing::JsonLines)))
        },
    },
    Path {
        name: "multipart_stream",
        prepare: |size| {
            // One part that arrives a piece at a time: a decoder that searches it again for each piece is quadratic.
            let body = ["--b\r\nContent-Type: text/plain\r\n\r\n", &"x".repeat(size), "\r\n--b--\r\n"].concat();
            let decode = |b: &String| {
                let pieces: Vec<_> = b.as_bytes().chunks(PIECE).map(|p| Ok(Bytes::copy_from_slice(p))).collect();
                let pieces = ByteStream::chunks(futures_util::stream::iter(pieces), None);
                let mut parts = __private::ItemStream::<Value>::multipart(None, pieces, "multipart/mixed; boundary=b");
                __private::block_on(futures_util::StreamExt::next(&mut parts)).is_some()
            };
            (body.len(), on(body, decode))
        },
    },
    Path {
        name: "sse_stream",
        prepare: |size| {
            let body = built(__private::sse_encode(&items(size)));
            (body.len(), on(body, |b| stream(b, __private::Framing::Sse)))
        },
    },
    Path {
        name: "route_mixed",
        prepare: |size| {
            // `/{a}-{b}.git` on a segment of dashes: every split of it ends in a dash.
            static NODES: [__private::Node; 2] = [
                __private::node(
                    &[],
                    &[(
                        &[
                            __private::Part::Var,
                            __private::Part::Lit("-"),
                            __private::Part::Var,
                            __private::Part::Lit(".git"),
                        ],
                        1,
                    )],
                    __private::Node::NONE,
                    __private::Node::NONE,
                ),
                __private::node(&[], &[], __private::Node::NONE, 0),
            ];
            let path = ["/", &"-".repeat(size / 16)].concat();
            (path.len(), on(path, |p| __private::route(&NODES, p).is_some()))
        },
    },
    Path {
        name: "unique_items",
        prepare: |size| {
            let items: Vec<Value> =
                (0..size.div_ceil(MIXED.len())).map(|i| serde_json::json!({"i": i, "note": MIXED})).collect::<Vec<_>>();
            let check = |v: &Vec<Value>| {
                let mut out = vec![];
                __private::check_unique(&mut out, &InstanceLocation::Root, v);
                out
            };
            (size, on(items, check))
        },
    },
    Path {
        name: "query_decode_array",
        prepare: |size| {
            let values = vec![MIXED.to_owned(); size.div_ceil(MIXED.len())];
            let mut out = vec![];
            built(__private::encode_query(&mut out, "q", &values, __private::Serialization::FORM));
            let query = out.join("&");
            let decode = |q: &String| {
                let pairs = __private::parse_query(q);
                __private::decode_query(
                    &pairs,
                    "q",
                    "/query/q",
                    __private::Style::Form,
                    __private::Shape::Array,
                    __private::Explode(true),
                )
                .ok()
                .flatten()
            };
            (query.len(), on(query, decode))
        },
    },
    Path {
        name: "query_list",
        prepare: |size| {
            let query = format!("q={}", long_list(size));
            let decode = |q: &String| {
                let pairs = __private::parse_query(q);
                let items =
                    __private::query_list(&pairs, "q", "/query/q", __private::Style::Form, __private::Explode(false));
                items.ok().flatten().map(|l| l.len())
            };
            (query.len(), on(query, decode))
        },
    },
    Path {
        name: "mixed_decode",
        prepare: |size| {
            let (content_type, body) = built(__private::mixed_encode(&items(size), "multipart/mixed", &[]));
            let body = Bytes::from(body);
            (
                body.len(),
                on((content_type, body), |(ct, b)| __private::mixed_decode::<Value, _>(None, ct, b.clone(), None)),
            )
        },
    },
    Path {
        name: "json_seq_decode",
        prepare: |size| {
            let body = built(__private::json_seq_encode(&items(size)));
            (body.len(), on(body, |b| __private::json_seq_decode::<Value, _>(None, b)))
        },
    },
    Path { name: "json_seq_encode", prepare: |size| (size, on(items(size), |i| __private::json_seq_encode(i))) },
    Path {
        name: "text_decode",
        prepare: |size| {
            let body = mixed(size).into_bytes();
            (body.len(), on(body, |b| __private::text_decode(None, b)))
        },
    },
    Path {
        name: "char_count",
        prepare: |size| {
            let text = mixed(size);
            (text.len(), on(text, |t| __private::char_count(t)))
        },
    },
    Path {
        name: "text_encode",
        prepare: |size| {
            let text = mixed(size);
            (text.len(), on(text, |t| __private::text_encode(t)))
        },
    },
    Path {
        name: "text_encode_as",
        prepare: |size| {
            let text = mixed(size);
            (text.len(), on(text, |t| __private::text_encode_as(t)))
        },
    },
    Path {
        name: "linkset_decode",
        prepare: |size| {
            let header = built(__private::linkset_encode(&links(size)));
            (header.len(), on(header, |h| __private::linkset_decode::<Value, _>(None, h)))
        },
    },
    Path { name: "linkset_encode", prepare: |size| (size, on(links(size), __private::linkset_encode)) },
    Path {
        name: "path_encode",
        prepare: |size| {
            let values = vec![MIXED.to_owned(); size.div_ceil(MIXED.len())];
            (size, on(values, |v| __private::encode_path("ids", v, __private::Serialization::SIMPLE)))
        },
    },
    Path {
        name: "query_encode",
        prepare: |size| {
            let values = vec![MIXED.to_owned(); size.div_ceil(MIXED.len())];
            let encode = |v: &Vec<String>| {
                let mut out = vec![];
                __private::encode_query(&mut out, "q", v, __private::Serialization::FORM).map(|()| out)
            };
            (size, on(values, encode))
        },
    },
    Path {
        name: "header_encode",
        prepare: |size| {
            let values = vec![MIXED.to_owned(); size.div_ceil(MIXED.len())];
            (size, on(values, |v| __private::encode_header(v, __private::Serialization::SIMPLE)))
        },
    },
    Path {
        name: "cookie_encode",
        prepare: |size| {
            let values = vec![MIXED.to_owned(); size.div_ceil(MIXED.len())];
            let encode = |v: &Vec<String>| {
                let mut out = vec![];
                __private::encode_cookie(&mut out, "c", v, __private::Serialization::FORM).map(|()| out)
            };
            (size, on(values, encode))
        },
    },
    Path { name: "base64_encode", prepare: |size| (size, on(raw(size), |b| __private::base64(b))) },
    Path {
        name: "base64_decode",
        prepare: |size| {
            let text = __private::base64(&raw(size));
            (text.len(), on(text, |t| __private::unbase64(t)))
        },
    },
    Path { name: "base64url_encode", prepare: |size| (size, on(__private::Base64Url(raw(size)), serde_json::to_vec)) },
    Path {
        name: "base64url_decode",
        prepare: |size| {
            let body = built(serde_json::to_vec(&__private::Base64Url(raw(size))));
            (body.len(), on(body, |b| serde_json::from_slice::<__private::Base64Url>(b)))
        },
    },
    Path {
        name: "route",
        prepare: |size| {
            let (nodes, path) = routes(size.div_ceil(ROUTE_BYTES));
            (size, on((nodes, path), |(n, p)| __private::route(n, p).map(|(leaf, _)| leaf)))
        },
    },
    Path {
        name: "first_header",
        prepare: |size| (size, on(tag_lines(size), |h| __private::first_header(h, "x-tag").map(|v| v.len()))),
    },
    Path {
        name: "joined_header",
        prepare: |size| (size, on(tag_lines(size), |h| __private::joined_header(h, "x-tag").map(|v| v.len()))),
    },
    Path {
        name: "header_lines",
        prepare: |size| (size, on(tag_lines(size), |h| __private::header_lines(h, "x-tag", __private::Shape::Array))),
    },
    Path {
        name: "check_body_media",
        prepare: |size| {
            (size, on(long_media_response(size), |r| __private::check_body_media(r, &["application/json"]).is_ok()))
        },
    },
    Path {
        name: "check_media_of",
        prepare: |size| {
            let (head, body) = long_media_response(size).into_parts();
            (size, on((head, body), |(h, b)| __private::check_media_of(h, b.bytes(), &["application/json"]).is_ok()))
        },
    },
    Path {
        name: "check_response_media",
        prepare: |size| {
            let media = long_media(size);
            (
                size,
                on(media, |m| {
                    __private::check_response_media(StatusCode::OK, m, Some(b"{}"), &["application/json"]).is_ok()
                }),
            )
        },
    },
    Path {
        name: "media_matches",
        prepare: |size| (size, on(long_media(size), |m| __private::media_matches(m, "application/json"))),
    },
    Path { name: "media_essence", prepare: |size| (size, on(long_media(size), |t| __private::media_essence(t).len())) },
    Path { name: "json_type", prepare: |size| (size, on(long_media(size), |t| __private::json_type(t))) },
    Path { name: "is_xml_media", prepare: |size| (size, on(long_media(size), |t| __private::is_xml_media(t))) },
    Path { name: "is_digits", prepare: |size| (size, on("1".repeat(size), |t| __private::is_digits(t))) },
    Path { name: "non_negative", prepare: |size| (size, on("1".repeat(size), |t| __private::non_negative(t))) },
    Path { name: "is_hex", prepare: |size| (size, on("f".repeat(size), |t| __private::is_hex(t))) },
    Path { name: "is_scheme", prepare: |size| (size, on("a".repeat(size), |t| __private::is_scheme(t))) },
    Path {
        name: "unescape_token",
        prepare: |size| (size, on("~1".repeat(size / 2), |t| __private::unescape_token(t).len())),
    },
    Path {
        name: "check_media",
        prepare: |size| (size, on(long_media(size), |m| __private::check_media(m, &["application/json"]).is_ok())),
    },
    Path {
        name: "negotiate",
        prepare: |size| {
            let accept: String = (0..size.div_ceil(24)).map(|i| format!("text/x{i:08};q=0.5, ")).collect();
            (size, on(accept, |a| __private::negotiate(Some(a), &["application/json", "application/xml"])))
        },
    },
    Path {
        name: "target",
        prepare: |size| {
            // `http::Uri` refuses a longer target, so no request carries one.
            let uri: http::Uri = built(format!("/r?{}", long_query(size.min(URI_MAX))).parse());
            (size.min(URI_MAX), on(uri, |u| __private::target("https://shop.example.com/v1", u)))
        },
    },
    Path {
        name: "normalize_path",
        prepare: |size| {
            let path = "/a/./b/../c//".repeat(size.div_ceil(13));
            (path.len(), on(path, |p| __private::normalize_path(p).len()))
        },
    },
    Path {
        name: "split_target",
        prepare: |size| {
            let target = format!("/products?{}", long_query(size));
            (target.len(), on(target, |t| __private::split_target(t).1.len()))
        },
    },
    Path {
        name: "parse_query_strict",
        prepare: |size| (size, on(long_query(size), |q| __private::parse_query_strict(q).is_ok())),
    },
    Path {
        name: "find_method",
        prepare: |size| {
            // The method of a request is any token a client sends.
            let method = "X".repeat(size);
            let methods: &[(&str, u8)] = &[("GET", 0), ("PUT", 1), ("DELETE", 2)];
            (size, on(method, move |m| __private::find_method(methods, m).is_some()))
        },
    },
    Path {
        name: "refuse",
        prepare: |size| {
            // A method that no operation declares is compared with every method of every path.
            let method = "X".repeat(size);
            let paths: &[&[(&str, u8)]] = &[&[("GET", 0), ("PUT", 1)], &[("POST", 2), ("DELETE", 3)]];
            (size, on(method, move |m| __private::refuse(paths, m, Rejection::NotFound)))
        },
    },
    Path {
        name: "check_auth",
        prepare: |size| {
            let query = format!("{}&key=secret", long_query(size));
            let auth = |q: &String| __private::check_auth(&http::HeaderMap::new(), q, KEY_IN_QUERY).is_some();
            (query.len(), on(query, auth))
        },
    },
    Path {
        name: "query_text",
        prepare: |size| {
            let query = format!("{}&last=1", long_query(size));
            let text = |q: &String| {
                let pairs = __private::parse_query(q);
                __private::query_text(&pairs, "last", "/query/last").ok().flatten().map(|v| v.len())
            };
            (query.len(), on(query, text))
        },
    },
    Path {
        name: "decode_querystring",
        prepare: |size| {
            (
                size,
                on(long_query(size), |q| {
                    __private::decode_querystring(q, "/query", __private::QueryMedia::Form).is_ok()
                }),
            )
        },
    },
    Path {
        name: "encode_querystring",
        prepare: |size| {
            let text = Value::from(long_query(size).replace('=', "[0]="));
            let encode = |v: &Value| {
                let mut out = vec![];
                __private::encode_querystring(&mut out, v, __private::QueryMedia::Text);
                out.len()
            };
            (size, on(text, encode))
        },
    },
    Path {
        name: "decode_path",
        prepare: |size| {
            let raw = format!(".{}", long_list(size));
            let decode = |r: &String| {
                __private::decode_path(
                    r,
                    "/path/p",
                    __private::Style::Label,
                    __private::Shape::Array,
                    __private::Explode(false),
                )
            };
            (raw.len(), on(raw, move |r| decode(r).is_ok()))
        },
    },
    Path {
        name: "path_text",
        prepare: |size| {
            let raw = "%C3%BC".repeat(size.div_ceil(6));
            (raw.len(), on(raw, |r| __private::path_text(r, __private::Style::Simple).map(|v| v.len())))
        },
    },
    Path {
        name: "path_param",
        prepare: |size| {
            let raw = long_list(size);
            let param = |r: &String| {
                __private::path_param::<Vec<String>>(&[r.as_str()], 0, __private::Style::Simple, "/path/p")
                    .map(|v| v.len())
            };
            (raw.len(), on(raw, param))
        },
    },
    Path {
        name: "decode_header",
        prepare: |size| {
            let raw = long_list(size);
            let decode = |r: &String| {
                __private::decode_header(
                    Some(r),
                    "/header/x",
                    __private::Style::Simple,
                    __private::Shape::Array,
                    __private::Explode(false),
                )
                .is_ok()
            };
            (raw.len(), on(raw, decode))
        },
    },
    Path { name: "json_header", prepare: |size| (size, on(named_object(size), |r| __private::json_header(r))) },
    Path {
        name: "decode_cookie",
        prepare: |size| {
            let (header, _) = cookies(size);
            let decode = |h: &String| {
                let (style, shape) = (__private::Style::Form, __private::Shape::Object);
                __private::decode_cookie(Some(h), "c", "/cookie/c", style, shape, __private::Explode(true)).is_ok()
            };
            (header.len(), on(header, decode))
        },
    },
    Path {
        name: "without_keys",
        prepare: |size| {
            let object: Value = built(serde_json::from_str(&named_object(size)));
            (size, on(object, |o| __private::without_keys(Some(o.clone()), &["page", "limit"]).is_some()))
        },
    },
    Path {
        name: "from_text",
        prepare: |size| {
            let text = mixed(size);
            (text.len(), on(text, |t| __private::from_text::<String>(Some(t.as_str().into()), "/query/q").is_ok()))
        },
    },
    Path {
        name: "from_param",
        prepare: |size| {
            let items: Value = long_list(size).split(',').map(|i| Value::String(i.to_owned())).collect();
            (size, on(items, |v| __private::from_param::<Vec<String>>(Some(v.clone()), "/query/q").is_ok()))
        },
    },
    Path {
        name: "from_list",
        prepare: |size| {
            let items: Vec<std::borrow::Cow<'static, str>> =
                long_list(size).split(',').map(|i| i.to_owned().into()).collect();
            (size, on(items, |v| __private::from_list::<Vec<String>>(Some(v.clone()), "/query/q").is_ok()))
        },
    },
    Path {
        name: "from_json_param",
        prepare: |size| {
            let text = Value::String(named_object(size));
            (size, on(text, |v| __private::from_json_param::<Value>(Some(v.clone()), "/header/x").is_ok()))
        },
    },
    Path {
        name: "text_decode_as",
        prepare: |size| {
            (size, on(mixed(size).into_bytes(), |b| __private::text_decode_as::<String, _>(None, b).is_ok()))
        },
    },
    Path {
        name: "utf8_text",
        prepare: |size| (size, on(mixed(size).into_bytes(), |b| __private::utf8_text(None, b).map(str::len).ok())),
    },
    Path { name: "header_text", prepare: |size| (size, on(raw(size), |b| __private::header_text(b).len())) },
    Path {
        name: "browser_refuses",
        prepare: |size| {
            let value = built(http::HeaderValue::from_str(&"v".repeat(size)));
            (size, on(value, |v| __private::browser_refuses("x-tag", v).is_some()))
        },
    },
    Path {
        name: "linkset_header",
        prepare: |size| {
            let link: String = (0..size.div_ceil(32))
                .map(|i| format!("</products?page={i}>; rel=\"next\""))
                .collect::<Vec<_>>()
                .join(", ");
            (link.len(), on(link, |l| __private::linkset_header(Some(l)).is_some()))
        },
    },
    Path {
        name: "part_header",
        prepare: |size| {
            let (content_type, body) = foreign_form(size);
            let header = |(ct, b): &(String, Vec<u8>)| __private::part_header(ct, b, "note", "content-disposition");
            (body.len(), on((content_type, body), header))
        },
    },
    Path {
        name: "multipart_encode_with",
        prepare: |size| {
            let headers = [("note", "x-note", "1".to_owned())];
            (size, on(upload(size), move |u| __private::multipart_encode_with(u, &[], &headers).is_ok()))
        },
    },
    Path {
        name: "form_encode_styled",
        prepare: |size| {
            let styles = [("f000000", __private::Serialization::FORM)];
            (size, on(fields(size), move |f| __private::form_encode_styled(f, &styles).is_ok()))
        },
    },
    Path {
        name: "form_encode_with",
        prepare: |size| {
            let styles = [("f000000", __private::Serialization::FORM)];
            (
                size,
                on(fields(size), move |f| {
                    __private::form_encode_with(f, &styles, &[("f000001", "application/json")]).is_ok()
                }),
            )
        },
    },
    Path {
        name: "form_decode_styled",
        prepare: |size| {
            let body = built(__private::form_encode(&fields(size)));
            let styles = [("f000000", __private::Style::Form, __private::Shape::Primitive, __private::Explode(true))];
            (body.len(), on(body, move |b| __private::form_decode_styled::<Value, _>(None, b, &styles).is_ok()))
        },
    },
    Path {
        name: "form_decode_with",
        prepare: |size| {
            let body = built(__private::form_encode(&fields(size)));
            let styles = [("f000000", __private::Style::Form, __private::Shape::Primitive, __private::Explode(true))];
            (body.len(), on(body, move |b| __private::form_decode_with::<Value, _>(None, b, &styles, &[]).is_ok()))
        },
    },
    Path {
        name: "json_text",
        prepare: |size| (size, on(named_object(size), |t| __private::json_text::<Value>(t).is_ok())),
    },
    Path {
        name: "set_blob_in",
        prepare: |size| {
            let blob = |b: &Vec<u8>| {
                let mut resp = __private::new_response(StatusCode::OK);
                let blob = Blob::from(Bytes::copy_from_slice(b)).with_media_type("image/png");
                __private::set_blob_in(&mut resp, "image/*", blob);
                resp
            };
            (size, on(raw(size), blob))
        },
    },
    Path {
        name: "serialize_tagged",
        prepare: |size| {
            let tagged = |o: &Order| {
                let mut out = Vec::new();
                __private::serialize_tagged(o, "kind", "order", &mut serde_json::Serializer::new(&mut out)).ok();
                out
            };
            (size, on(order(size), tagged))
        },
    },
    Path {
        name: "not_one_of",
        prepare: |size| {
            let allowed = |v: &String| __private::not_one_of(&v.split(' ').collect::<Vec<_>>()).to_string().len();
            (size, on(mixed(size), allowed))
        },
    },
    Path {
        name: "check_format",
        prepare: |size| {
            let check = |v: &String| {
                let mut out = violations();
                __private::check_format(&mut out, &InstanceLocation::Root, v, "date-time");
                out
            };
            (size, on(mixed(size), check))
        },
    },
    Path {
        name: "check_decimal128",
        prepare: |size| {
            let check = |v: &String| {
                let mut out = violations();
                __private::check_decimal128(&mut out, &InstanceLocation::Root, v);
                out
            };
            (size, on(long_decimal(size), check))
        },
    },
    Path {
        name: "check_decimal_range",
        prepare: |size| {
            let check = |v: &String| {
                let mut out = violations();
                let bounds = __private::Bounds { max: Some("100.5"), ..__private::Bounds::NONE };
                __private::check_decimal_range(&mut out, &InstanceLocation::Root, v, bounds);
                out
            };
            (size, on(long_decimal(size), check))
        },
    },
    Path {
        name: "check_multiple_text",
        prepare: |size| {
            let check = |v: &String| {
                let mut out = violations();
                __private::check_multiple_text(&mut out, &InstanceLocation::Root, v, "0.25");
                out
            };
            (size, on(long_decimal(size), check))
        },
    },
    Path { name: "is_multiple", prepare: |size| (size, on(long_decimal(size), |v| __private::is_multiple(v, "0.25"))) },
    Path { name: "compare", prepare: |size| (size, on(long_decimal(size), |v| __private::compare(v, "0.25"))) },
    Path {
        name: "check_multiple",
        prepare: |size| {
            // One number, whatever the size of the body: its text is in exponent form.
            let check = |v: &f64| {
                let mut out = violations();
                __private::check_multiple(&mut out, &InstanceLocation::Root, *v, "0.25");
                out
            };
            (size, on(f64::from(u32::try_from(size).unwrap_or(u32::MAX)), check))
        },
    },
    Path {
        name: "check_len",
        prepare: |size| {
            let check = |v: &String| {
                let mut out = violations();
                __private::check_len(
                    &mut out,
                    &InstanceLocation::Root,
                    v.len(),
                    Some(1),
                    Some(10),
                    __private::Counted::Characters,
                );
                out
            };
            (size, on(mixed(size), check))
        },
    },
    Path {
        name: "check_required",
        prepare: |size| {
            let object: serde_json::Map<String, Value> = built(serde_json::from_str(&named_object(size)));
            let check = |o: &serde_json::Map<String, Value>| {
                let mut out = violations();
                __private::check_required(&mut out, &InstanceLocation::Root, |n| o.contains_key(n), &["id", "name"]);
                out
            };
            (size, on(object, check))
        },
    },
    Path {
        name: "fits",
        prepare: |size| {
            let members = (0..size.div_ceil(18)).map(|i| (format!("x-{i:08}").into(), __private::Content::U64(1)));
            let content = __private::Content::Map(members.collect());
            let fields: &[(&str, __private::Presence, &[__private::Kind])] =
                &[("id", __private::Presence::Optional, &[__private::Kind::Integer])];
            (size, on(content, move |c| __private::fits_fields(c, fields)))
        },
    },
    Path {
        name: "kept",
        prepare: |size| {
            let members = (0..size.div_ceil(18)).map(|i| (format!("x-{i:08}").into(), __private::Content::U64(1)));
            let content = __private::Content::Map(members.collect());
            (size, on(content, |c| __private::kept_members(c, __private::Members::Declared(&["id", "name"]))))
        },
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "pattern_matches",
        prepare: |size| {
            (
                size,
                on("a".repeat(size), |s| {
                    __private::pattern_matches(&mut violations(), &InstanceLocation::Root, &LETTERS, s)
                }),
            )
        },
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "pattern_matches_dyn",
        prepare: |size| (size, on("a".repeat(size), |s| __private::pattern_matches_dyn("^a+$", s).ok())),
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "check_pattern",
        prepare: |size| {
            let check = |s: &String| {
                let mut out = violations();
                __private::check_pattern(&mut out, &InstanceLocation::Root, &LETTERS, s);
                out
            };
            (size, on("a".repeat(size), check))
        },
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "check_closed_name",
        prepare: |size| {
            let check = |s: &String| {
                let mut out = violations();
                __private::check_closed_name(&mut out, &InstanceLocation::Root, &LETTERS, s);
                out
            };
            (size, on("a".repeat(size), check))
        },
    },
    Path {
        name: "violation_of",
        prepare: |size| {
            let record = |e: &String| {
                let mut out = violations();
                __private::violation_of(&mut out, &InstanceLocation::Root, "", e);
                out
            };
            (size, on("x".repeat(size), record))
        },
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "pattern_entries",
        prepare: |size| {
            let read = |t: &String| {
                let mut d = serde_json::Deserializer::from_str(t);
                __private::pattern_entries::<_, String>(&mut d, &["^x-", "^y-"], 0).map(|m| m.len()).ok()
            };
            (size, on(named_object(size), read))
        },
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "other_entries",
        prepare: |size| {
            let read = |t: &String| {
                let mut d = serde_json::Deserializer::from_str(t);
                __private::other_entries::<_, String>(&mut d, &["^y-"]).map(|m| m.len()).ok()
            };
            (size, on(named_object(size), read))
        },
    },
    #[cfg(feature = "pattern")]
    Path {
        name: "no_other_entries",
        prepare: |size| {
            let read = |t: &String| {
                let mut d = serde_json::Deserializer::from_str(t);
                __private::no_other_entries(&mut d, &["^x-"]).is_ok()
            };
            (size, on(named_object(size), read))
        },
    },
    #[cfg(feature = "websocket")]
    Path {
        name: "accept_key",
        prepare: |size| {
            // A client may send a `Sec-WebSocket-Key` of any length: the server hashes it before it checks it.
            let key = raw(size);
            (key.len(), on(key, |k| accept_key(k)))
        },
    },
    #[cfg(feature = "websocket")]
    Path {
        name: "decode_correlated",
        prepare: |size| {
            let text = String::from_utf8(built(__private::json_encode(&order(size)))).unwrap_or_default();
            let len = text.len();
            let message = Message::Text(text);
            let decode = |m: &Message| decode_correlated::<Order>(m, &["/customer", "/id"]).is_ok();
            (len, on(message, decode))
        },
    },
    #[cfg(feature = "websocket")]
    Path {
        name: "encode_correlated",
        prepare: |size| {
            let order = order(size);
            let len = built(__private::json_encode(&order)).len();
            let encode = |o: &Order| encode_correlated(o, "/id", Some(Value::from(7))).is_ok();
            (len, on(order, encode))
        },
    },
];
