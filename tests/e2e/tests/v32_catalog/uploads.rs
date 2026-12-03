//! A photo upload that names a version the shop no longer has: refused before its body is read.

use honig::Body;
use honig::ByteStream;
use honig::Bytes;
use honig::http::HeaderValue;
use honig::http::Request;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::StreamExt as _;

use crate::{Shop, api};

/// A request of the staff to the catalog.
fn request(method: &str, uri: &str, if_match: Option<&str>, body: honig::Body) -> honig::Request {
    let mut req = Request::builder().method(method).uri(uri).header("authorization", "Bearer secret");
    if let Some(etag) = if_match {
        req = req.header("if-match", etag);
    }
    req.body(body).unwrap()
}

#[test]
fn a_stale_upload_is_refused_before_its_body_is_read() {
    let service = api::Server::new(Shop::default()).into_service();
    let mut add = request(
        "POST",
        "/api/internal/v1/products",
        None,
        Body::from(br#"{"kind": "jar", "name": "Acacia honey"}"#.to_vec()),
    );
    add.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
    assert_eq!(honig::block_on(service.handle(add)).status(), 201);
    let polls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&polls);
    let chunks = futures_util::stream::iter([vec![0x89, b'P', b'N', b'G']]).map(move |chunk| {
        counted.fetch_add(1, Ordering::Relaxed);
        Ok(Bytes::from(chunk))
    });
    let mut put = request(
        "PUT",
        "/api/internal/v1/products/0/photo",
        Some("\"v7\""),
        Body::stream(ByteStream::chunks(chunks, None)),
    );
    put.headers_mut().insert("content-type", HeaderValue::from_static("image/png"));
    assert_eq!(honig::block_on(service.handle(put)).status(), 412);
    assert_eq!(polls.load(Ordering::Relaxed), 0, "no chunk of the photo was read");
}
