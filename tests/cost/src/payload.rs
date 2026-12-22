//! The payload of each path: its size and the request bodies of that size.

use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Bytes;

use crate::v32_sse_items;

/// The payload of every path in bytes, set before the routers serve.
pub static SIZE: AtomicUsize = AtomicUsize::new(0);
/// The chunks of a download and the frames of a request body: 64 KiB, as a socket delivers them.
pub const FRAME: usize = 64 << 10;
/// About the bytes of one SSE or JSON Lines item on the wire.
pub(crate) const ITEM: usize = 32;
/// The bytes of items that one chunk of a hand-rolled feed gathers when they are ready, as the generated side does.
pub(crate) const READY_BYTES: usize = 16 << 10;
/// About the bytes of one manifest entry in JSON.
pub(crate) const ENTRY: usize = 26;
/// The largest body either side accepts: above the largest size.
pub(crate) const LIMIT: usize = 64 << 20;

pub(crate) fn size() -> usize {
    SIZE.load(Ordering::Relaxed)
}

pub(crate) fn chunks() -> impl Iterator<Item = Vec<u8>> + Send {
    let n = size();
    (0..n.div_ceil(FRAME)).map(move |i| vec![7; FRAME.min(n - i * FRAME)])
}

/// The hive whose updates the streamed paths send.
pub(crate) const HIVE: &str = "north";

/// The `i`th update of hive `name`.
pub(crate) fn hive(name: &str, i: usize) -> v32_sse_items::api::types::HiveEvent {
    v32_sse_items::api::types::HiveEvent::new(name, i64::try_from(i).unwrap_or_default())
}

/// The update `i` of `hive` with an `id`: an event written field by field.
pub(crate) fn hive_update(hive: &str, i: usize) -> v32_sse_items::api::types::HiveUpdatesOkItem {
    let data = [("hive".to_owned(), hive.into()), ("jars".to_owned(), i.into())];
    v32_sse_items::api::types::builders::HiveUpdatesOkItem {}.id(format!("u{i}")).data(data).build()
}

pub(crate) fn items() -> usize {
    (size() / ITEM).max(1)
}

/// The entries of the manifest at [`SIZE`]: one photo path each.
pub fn manifest() -> Vec<String> {
    (0..(size() / ENTRY).max(1)).map(|i| format!("photos/product-{i:08}.jpg")).collect()
}

/// A request body of `n` bytes for the upload.
pub fn upload_body(n: usize) -> Bytes {
    (0..n).map(|i| u8::try_from(i * 31 % 251).unwrap_or_default()).collect::<Vec<u8>>().into()
}

/// A multipart body whose `scan` part is `n` bytes in base64, broken into MIME lines.
pub fn scan_body(n: usize) -> Bytes {
    scan_form(&upload_body(n))
}

/// A multipart body whose `scan` part is `raw` in base64, broken into MIME lines.
pub fn scan_form(raw: &[u8]) -> Bytes {
    // Each line ends in CRLF, the last one too: the CRLF of the closing delimiter.
    let lines = encodify::base64::MIME.encode(raw);
    let mut body =
        b"--XyZ\r\nContent-Disposition: form-data; name=\"scan\"\r\nContent-Transfer-Encoding: base64\r\n\r\n".to_vec();
    body.extend_from_slice(lines.as_bytes());
    body.extend_from_slice(b"--XyZ--\r\n");
    body.into()
}

/// About the bytes of one part of [`batch_body`].
const BATCH_PART: usize = 70;

/// A `multipart/mixed` batch of about `n` bytes: one JSON line per part, its `Content-Type` in mixed case.
pub fn batch_body(n: usize) -> Bytes {
    let mut body = String::new();
    for i in 0..(n / BATCH_PART).max(1) {
        body.push_str("--batch\r\nContent-Type: Application/JSON\r\n\r\n");
        body.push_str(&format!(r#"{{"sku": "kb-{i:04}", "quantity": {}}}"#, i % 9 + 1));
        body.push_str("\r\n");
    }
    body.push_str("--batch--\r\n");
    body.into()
}

/// The content type of [`batch_body`].
pub const BATCH_TYPE: &str = "multipart/mixed; boundary=batch";

/// The content type of [`scan_body`] and [`order_form`].
pub const SCAN_TYPE: &str = "multipart/form-data; boundary=XyZ";

/// About the bytes of one line of an order form: its `skus` part and its `quantities` part.
const FORM_LINE: usize = 170;

/// An order as a multipart form of about `n` bytes: a `buyer` and a `gift` part, then a `skus` and a `quantities` part
/// per line.
pub fn order_form(n: usize) -> Bytes {
    let part = |name: &str, value: &str| {
        format!("--XyZ\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
    };
    let mut body = [part("buyer", "Anne"), part("gift", "true")].concat();
    for i in 0..(n / FORM_LINE).max(1) {
        body.push_str(&part("skus", &format!("SKU-{:04}", i % 10_000)));
        body.push_str(&part("quantities", &(1 + i % 5).to_string()));
    }
    body.push_str("--XyZ--\r\n");
    body.into()
}

/// About the bytes of one line of a quote in JSON.
const QUOTE_LINE: usize = 32;

/// A quote request as a multipart form of about `n` bytes: a `buyer` part, then its lines as one JSON part.
pub fn quote_form(n: usize) -> Bytes {
    let lines: Vec<String> = (0..(n / QUOTE_LINE).max(1))
        .map(|i| format!(r#"{{"sku":"SKU-{:04}","quantity":{}}}"#, i % 10_000, 1 + i % 5))
        .collect();
    format!(
        "--XyZ\r\nContent-Disposition: form-data; name=\"buyer\"\r\n\r\nAnne\r\n--XyZ\r\nContent-Disposition: form-data; \
         name=\"lines\"\r\nContent-Type: application/json\r\n\r\n[{}]\r\n--XyZ--\r\n",
        lines.join(",")
    )
    .into()
}

/// About the bytes of one parcel in the XML of a shipment.
pub const PARCEL: usize = 64;

/// A shipment in XML of about `n` bytes: its parcels grow with it.
pub fn shipment_body(n: usize) -> Bytes {
    let parcels: String = (0..(n / PARCEL).max(1))
        .map(|i| format!("<parcel><name>Parcel {i}</name><grams>{}</grams></parcel>", 1900 + i % 100))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><sh:shipment xmlns:sh=\"https://example.com/shipments\" id=\"1\">\
         <recipient>Anne</recipient><parcels>{parcels}</parcels></sh:shipment>"
    )
    .into()
}

/// The manifest in JSON: a body of about `n` bytes.
pub fn manifest_body() -> Bytes {
    serde_json::to_vec(&manifest()).unwrap_or_default().into()
}

/// About the bytes of one line of an order in JSON.
const ORDER_LINE: usize = 100;

/// An order in JSON of about `n` bytes: its lines grow with it. With `refused`, the last line orders none.
pub fn order_body(n: usize, refused: bool) -> Bytes {
    let count = (n / ORDER_LINE).max(1);
    let lines: Vec<String> = (0..count)
        .map(|i| {
            let quantity = if refused && i + 1 == count { 0 } else { 1 + i % 5 };
            let (sku, cents) = (i % 10_000, 1900 + i % 100);
            format!(
                r#"{{"sku":"SKU-{sku:04}","quantity":{quantity},"price":{{"cents":{cents},"currency":"EUR"}},"tags":["gift","fragile"]}}"#
            )
        })
        .collect();
    let buyer = r#"{"name":"Anne","address":{"street":"1 Market Square","postcode":"10115"}}"#;
    format!(r#"{{"buyer":{buyer},"lines":[{}]}}"#, lines.join(",")).into()
}

/// A JSON object of `n` bytes or so: free-form records with an escaped quote in each title.
pub fn document_body(n: usize) -> Bytes {
    let count = (n / DOCUMENT_RECORD).max(1);
    let records: Vec<String> = (0..count)
        .map(|i| {
            format!(
                r#"{{"uid":{i},"title":"Panel \"{}\"","price":{}.5,"tags":["gift","fragile"]}}"#,
                i % 100,
                19 + i % 7
            )
        })
        .collect();
    format!(r#"{{"version":4,"records":[{}]}}"#, records.join(",")).into()
}

/// A refund of `n` bytes or so: the records of [`document_body`].
pub fn return_body(n: usize) -> Bytes {
    with_records(br#"{"refund":4,"#, n)
}

/// A refund claim of `n` bytes or so: its `kind` first, then the records of [`document_body`].
pub fn claim_body(n: usize) -> Bytes {
    with_records(br#"{"kind":"refund","#, n)
}

/// Returns `head`, the start of an object, followed by the records of [`document_body`].
fn with_records(head: &[u8], n: usize) -> Bytes {
    let document = document_body(n);
    let records = document.strip_prefix(br#"{"version":4,"#).unwrap_or(&document);
    [head, records].concat().into()
}

const DOCUMENT_RECORD: usize = 70;

/// A form of an address whose `tags` and `address` fields have a style: it is small whatever the size.
pub fn address_body() -> Bytes {
    Bytes::from_static(b"name=Alice&tags=gift,fragile&notes=boxed&notes=dry&address%5Bstreet%5D=1+Market+Square&address%5Bpostcode%5D=10115")
}

/// The uid, title and price of each record of a return of about [`SIZE`] bytes, as [`return_body`] writes them.
pub(crate) fn return_records() -> impl Iterator<Item = (i64, String, f64)> {
    (0..(size() / DOCUMENT_RECORD).max(1)).map(|i| {
        let n = i64::try_from(i).unwrap_or_default();
        (n, format!("Panel \"{}\"", n % 100), 19.5 + f64::from(u8::try_from(n % 7).unwrap_or_default()))
    })
}

/// The tags of every record.
pub(crate) fn gift_tags() -> Vec<String> {
    vec!["gift".to_owned(), "fragile".to_owned()]
}

/// A form of a member: it is small whatever the size.
pub fn member_body() -> Bytes {
    Bytes::from_static(b"name=Alice&age=30&tier=gold")
}
