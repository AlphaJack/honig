//! The page "Deploy" of the book: compression outside the server, the body limit on the inflated body, and `415` for
//! a compressed body that reaches the server.

use honig::Body;
use honig::http::{Request, Response, StatusCode, header};
use std::convert::Infallible;
use std::io::Write as _;

use tower::{Service, ServiceExt as _};

use super::{Shop, api};

/// The API with gzip both ways. The layers sit outside the server: it sees the inflated body, so `max_body_bytes`
/// counts the bytes after decompression.
fn compressed(
    limit: usize,
) -> impl Service<Request<Body>, Response = Response<impl http_body::Body>, Error = Infallible> + Clone {
    tower::ServiceBuilder::new()
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(tower_http::decompression::RequestDecompressionLayer::new())
        .service(api::Server::new(Shop::default()).max_body_bytes(limit).into_service())
}

/// Returns `bytes` compressed with gzip.
fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(vec![], flate2::Compression::best());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// A product whose name is `len` bytes long.
fn product(len: usize) -> Vec<u8> {
    format!(r#"{{"kind": "jar", "name": "{}"}}"#, "a".repeat(len)).into_bytes()
}

/// A request of the staff that adds the product `body`, compressed with gzip.
fn add(body: &[u8]) -> Request<Body> {
    send("gzip", gzip(body))
}

/// A request of the staff that adds a product: `body` in the `Content-Encoding` `encoding`.
fn send(encoding: &str, body: Vec<u8>) -> Request<Body> {
    Request::post("/api/internal/v1/products")
        .header("host", "localhost")
        .header("authorization", "Bearer secret")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_ENCODING, encoding)
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn a_compressed_body_counts_against_the_limit_once_inflated() {
    let small = gzip(&product(3_000_000));
    assert!(small.len() < 10_000, "{}", small.len());
    let refused = compressed(1024 * 1024).oneshot(add(&product(3_000_000))).await.unwrap();
    assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let added = compressed(1024 * 1024).oneshot(add(&product(100))).await.unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn a_compressed_body_without_the_layer_is_refused_before_it_decodes() {
    let server = || api::Server::new(Shop::default()).into_service();
    let refused = server().oneshot(add(&product(3))).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(refused.headers()[header::ACCEPT_ENCODING], "identity");
    let plain = server().oneshot(send("identity", product(3))).await.unwrap();
    assert_eq!(plain.status(), StatusCode::CREATED);
}
