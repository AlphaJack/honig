//! Deploy: the API behind a proxy, with gzip both ways and a limit on the inflated body.

use honig::Body;
use honig::http::{Request, header};
use shop::Shop;
use shop::api::internal as api;
use std::io::Write as _;
use tower::ServiceExt as _;

/// A request of the staff that adds a jar whose name is `len` bytes long. Its body is compressed with gzip.
fn add_jar(len: usize) -> Result<Request<Body>, Box<dyn std::error::Error>> {
    let json = format!(r#"{{"kind": "jar", "name": "{}"}}"#, "a".repeat(len));
    let mut gzip = flate2::write::GzEncoder::new(vec![], flate2::Compression::best());
    gzip.write_all(json.as_bytes())?;
    let body = gzip.finish()?;
    println!("upload:    {} bytes of gzip, {} bytes inflated", body.len(), json.len());
    Ok(Request::post("/products")
        .header(header::HOST, "localhost")
        .header(header::AUTHORIZATION, format!("Bearer {}", shop::TOKEN))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_ENCODING, "gzip")
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Body::from(body))?)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The compression layers sit outside the server, so the server sees the inflated body and `max_body_bytes` counts
    // it.
    let service = tower::ServiceBuilder::new()
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(tower_http::decompression::RequestDecompressionLayer::new())
        .service(api::Server::new(Shop::default()).max_body_bytes(1024 * 1024).into_service());

    for len in [100, 3_000_000] {
        let answer = service.clone().oneshot(add_jar(len)?).await?;
        let encoding = answer.headers().get(header::CONTENT_ENCODING).and_then(|value| value.to_str().ok());
        println!("answer:    {} in {}", answer.status(), encoding.unwrap_or("plain text"));
    }
    Ok(())
}
