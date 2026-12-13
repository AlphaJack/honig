//! How much memory the decoding of an XML body needs beyond the body itself. A global allocator counts it. So the
//! number is exact and the same on every machine. It is its own test binary because the allocator is process-wide.

#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

use bench_support::counting::{self, Counting};
use honig::__private::{Placement, XmlField, XmlNode, XmlShape, xml_decode, xml_encode_root};
use serde::{Deserialize, Serialize};

#[global_allocator]
static ALLOC: Counting = Counting;

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "decoded, never used")]
struct Order {
    id: String,
    lines: Vec<Line>,
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "decoded, never used")]
struct Line {
    sku: String,
    qty: i64,
    note: String,
}

const fn field(wire: &'static str, placement: Placement, child: Option<fn() -> &'static XmlNode>) -> XmlField<XmlNode> {
    let item = if matches!(placement, Placement::List) { "line" } else { wire };
    XmlField { placement, required: true, item, child, ..XmlField::new(wire) }
}

static LINE: XmlNode = XmlNode {
    name: "line",
    namespace: "",
    prefix: "",
    fields: &[
        field("sku", Placement::Attribute, None),
        field("qty", Placement::Element, None),
        field("note", Placement::Element, None),
    ],
};

static ORDER: XmlNode = XmlNode {
    name: "order",
    namespace: "",
    prefix: "",
    fields: &[field("id", Placement::Attribute, None), field("lines", Placement::List, Some(|| &LINE))],
};

impl XmlShape for Order {
    fn xml() -> &'static XmlNode {
        &ORDER
    }
}

/// Peak heap past which decoding has regressed.
const MAX_OVERHEAD: f64 = 5.5;

/// Lines in the body: about 4 MiB of XML.
const LINES: usize = 50_000;

/// Peak heap during the decode beyond what was live before it divided by the size of the body.
fn overhead(body: &[u8]) -> f64 {
    let mark = counting::start();
    let order = xml_decode::<Order, _>(Some(200), body).unwrap();
    let (_, peak) = mark.stop();
    drop(order);
    #[expect(clippy::cast_precision_loss, reason = "a ratio of sizes far below 2^52")]
    let ratio = peak as f64 / body.len() as f64;
    ratio
}

#[test]
fn decoding_xml_takes_a_bounded_multiple_of_the_body() {
    let lines: String = (0..LINES)
        .map(|i| format!("<line sku=\"SKU-{i:08}\"><qty>{}</qty><note>handle with care</note></line>", i % 97))
        .collect();
    let body = format!("<?xml version=\"1.0\"?><order id=\"o-1\">{lines}</order>").into_bytes();
    let ratio = overhead(&body);
    println!("xml_decode: {} bytes, peak {ratio:.2}x the body", body.len());
    assert!(ratio < MAX_OVERHEAD, "decoding needs {ratio:.2}x the body, past {MAX_OVERHEAD}x");
}

/// Elements that the shape does not list.
const UNKNOWN: u64 = 1_000;

/// A body with elements that the shape does not list goes through the converted elements. Each costs its value and
/// its name once: two names, the text, the children and the object they become.
#[test]
fn an_unlisted_element_costs_its_name_once() {
    let unknown = "<extra><note>gift</note></extra>".repeat(usize::try_from(UNKNOWN).unwrap());
    let body = format!("<order id=\"o-1\">{unknown}</order>").into_bytes();
    let mark = counting::start();
    let order = xml_decode::<Order, _>(Some(200), &body).unwrap();
    let (allocations, _) = mark.stop();
    drop(order);
    println!("{UNKNOWN} unlisted elements: {allocations} allocations");
    assert!(allocations <= 6 * UNKNOWN, "{UNKNOWN} unlisted elements took {allocations} allocations");
}

#[derive(Serialize)]
struct Remark {
    text: String,
}

static REMARK: XmlNode = XmlNode {
    name: "remark",
    namespace: "",
    prefix: "",
    fields: &[XmlField { placement: Placement::Text, cdata: true, ..XmlField::new("text") }],
};

static REMARK_LIST: XmlNode = XmlNode {
    name: "remarks",
    namespace: "",
    prefix: "",
    fields: &[XmlField {
        placement: Placement::List,
        item: "remark",
        child: Some(|| &REMARK),
        ..XmlField::new("value")
    }],
};

/// Remarks in the encoded list.
const REMARKS: u64 = 1_000;

/// The text of a CDATA section is written as it is: no copy unless it holds `]]>`.
#[test]
fn cdata_text_is_written_without_a_copy() {
    let remarks: Vec<Remark> = (0..REMARKS).map(|_| Remark { text: "fragile <glass>".to_owned() }).collect();
    let mark = counting::start();
    let body = xml_encode_root(&remarks, &REMARK_LIST).unwrap();
    let (allocations, _) = mark.stop();
    assert!(String::from_utf8(body).unwrap().contains("<![CDATA[fragile <glass>]]>"));
    println!("{REMARKS} CDATA remarks: {allocations} allocations");
    assert!(allocations <= REMARKS / 10, "{REMARKS} CDATA remarks took {allocations} allocations");
}

/// A label whose description declares its attribute after its element.
#[derive(Serialize)]
struct Label {
    note: String,
    sku: String,
}

static LABEL: XmlNode = XmlNode {
    name: "label",
    namespace: "",
    prefix: "",
    fields: &[XmlField::new("note"), XmlField { placement: Placement::Attribute, ..XmlField::new("sku") }],
};

static LABEL_LIST: XmlNode = XmlNode {
    name: "labels",
    namespace: "",
    prefix: "",
    fields: &[XmlField { placement: Placement::List, item: "label", child: Some(|| &LABEL), ..XmlField::new("value") }],
};

/// Labels in the encoded list.
const LABELS: u64 = 1_000;

/// An attribute that comes after an element moves into the start tag as it is written: the label is not written a
/// second time in the order of its shape.
#[test]
fn an_attribute_after_an_element_is_written_once() {
    let labels: Vec<Label> =
        (0..LABELS).map(|i| Label { note: "fragile".to_owned(), sku: format!("SKU-{i}") }).collect();
    let mark = counting::start();
    let body = xml_encode_root(&labels, &LABEL_LIST).unwrap();
    let (allocations, _) = mark.stop();
    assert!(String::from_utf8(body).unwrap().contains(r#"<label sku="SKU-7"><note>fragile</note></label>"#));
    println!("{LABELS} labels with a late attribute: {allocations} allocations");
    assert!(allocations <= LABELS + LABELS / 10, "{LABELS} labels took {allocations} allocations");
}
