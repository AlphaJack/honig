//! The paths that the `simd` feature speeds up from 256 B to 16 MiB. Run it with and without `--features simd`.
//! Throughput is per input byte.

#![expect(clippy::expect_used, reason = "a bench fails loudly on input it built itself")]

#[path = "support/order.rs"]
mod order;

use bench_support::timed::{self, SIZES};
use divan::Bencher;
use divan::counter::BytesCount;
use honig::__private as runtime;
use honig::Bytes;
use order::Order;

const BOUNDARY: &str = "boundary-7d1a2c";

fn main() {
    timed::main(20);
}

/// An order of about `size` bytes of JSON with non-ASCII text for the UTF-8 check.
fn order(size: usize) -> Vec<u8> {
    let line = |i: usize| {
        format!(
            "{{\"sku\":\"SKU-{i:08}\",\"qty\":{},\"price\":19.99,\"note\":\"fragile, \u{fc}n\u{ef}c\u{f6}d\u{e9}\"}}",
            i % 7 + 1
        )
    };
    let lines: Vec<String> = (0..size / line(0).len()).map(line).collect();
    format!(r#"{{"id":7,"customer":"ACME","lines":[{}]}}"#, lines.join(",")).into_bytes()
}

fn raw(size: usize) -> Vec<u8> {
    (0..size).map(|i| u8::try_from(i * 31 % 251).unwrap_or(0)).collect::<Vec<_>>()
}

#[divan::bench(args = SIZES)]
fn json_decode(b: Bencher<'_, '_>, size: usize) {
    let body = order(size);
    b.counter(BytesCount::of_slice(&body)).bench(|| runtime::json_decode::<Order>(None, divan::black_box(&body)));
}

#[divan::bench(args = SIZES)]
fn json_encode(b: Bencher<'_, '_>, size: usize) {
    let body = order(size);
    let order: Order = serde_json::from_slice(&body).expect("an order");
    b.counter(BytesCount::of_slice(&body)).bench(|| runtime::json_encode(divan::black_box(&order)));
}

/// A text body: the UTF-8 check and a copy into a `String`.
#[divan::bench(args = SIZES)]
fn text_decode(b: Bencher<'_, '_>, size: usize) {
    let body = order(size);
    b.counter(BytesCount::of_slice(&body)).bench(|| runtime::text_decode(None, divan::black_box(&body)));
}

#[divan::bench(args = SIZES)]
fn base64_encode(b: Bencher<'_, '_>, size: usize) {
    let data = raw(size);
    b.counter(BytesCount::of_slice(&data)).bench(|| runtime::base64(divan::black_box(&data)));
}

#[divan::bench(args = SIZES)]
fn base64_decode(b: Bencher<'_, '_>, size: usize) {
    let text = runtime::base64(&raw(size));
    b.counter(BytesCount::of_str(&text)).bench(|| runtime::unbase64(divan::black_box(&text)));
}

#[derive(serde::Deserialize)]
struct Upload {
    #[expect(dead_code, reason = "decoded to be measured")]
    file: runtime::Binary,
}

/// A form with one file part: the boundary and header searches and then the part kept as bytes.
#[divan::bench(args = SIZES)]
fn multipart_decode(b: Bencher<'_, '_>, size: usize) {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"f.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend(raw(size));
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let body = Bytes::from(body);
    b.counter(BytesCount::of_slice(&body)).bench(|| {
        runtime::multipart_decode::<Upload>(None, &content_type, divan::black_box(body.clone())).expect("a form")
    });
}

#[derive(serde::Deserialize)]
struct Note {
    #[expect(dead_code, reason = "decoded to be measured")]
    note: String,
}

/// A form with one text part: the UTF-8 check and a copy into a `String`.
#[divan::bench(args = SIZES)]
fn multipart_text_decode(b: Bencher<'_, '_>, size: usize) {
    let mut body =
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\nContent-Type: text/plain\r\n\r\n")
            .into_bytes();
    body.extend(order(size));
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let body = Bytes::from(body);
    b.counter(BytesCount::of_slice(&body)).bench(|| {
        runtime::multipart_decode::<Note>(None, &content_type, divan::black_box(body.clone())).expect("a form")
    });
}

/// A form with one file part in base64 at 76 columns with CRLF.
#[divan::bench(args = SIZES)]
fn multipart_base64_decode(b: Bencher<'_, '_>, size: usize) {
    let text = runtime::base64(&raw(size));
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"f.bin\"\r\n\
         Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\n\r\n"
    )
    .into_bytes();
    for line in text.as_bytes().chunks(76) {
        body.extend_from_slice(line);
        body.extend_from_slice(b"\r\n");
    }
    body.extend(format!("--{BOUNDARY}--\r\n").into_bytes());
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let body = Bytes::from(body);
    b.counter(BytesCount::of_slice(&body)).bench(|| {
        runtime::multipart_decode::<Upload>(None, &content_type, divan::black_box(body.clone())).expect("a form")
    });
}

#[divan::bench(args = SIZES)]
fn base64url_encode(b: Bencher<'_, '_>, size: usize) {
    let data = honig::Base64Url(raw(size));
    b.counter(BytesCount::of_slice(&data.0)).bench(|| serde_json::to_vec(divan::black_box(&data)));
}

/// A form with one text part in quoted-printable: non-ASCII escaped and lines of 76 with soft breaks.
#[divan::bench(args = SIZES)]
fn multipart_quoted_printable_decode(b: Bencher<'_, '_>, size: usize) {
    let mut encoded = Vec::new();
    let mut column = 0;
    for byte in order(size) {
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
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\
         Content-Type: text/plain\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n"
    )
    .into_bytes();
    body.extend(encoded);
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let body = Bytes::from(body);
    b.counter(BytesCount::of_slice(&body)).bench(|| {
        runtime::multipart_decode::<Note>(None, &content_type, divan::black_box(body.clone())).expect("a form")
    });
}
