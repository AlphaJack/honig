//! Deploy: the API for a web app on another site, with gzip both ways and a limit on the inflated body.

use honig::Body;
use honig::http::{HeaderName, HeaderValue, Method, Request, header};
use shop::Shop;
use shop::api::internal as api;
use std::io::Write as _;
use tower::ServiceExt as _;

/// The origin of the web app that signs in with the session cookie.
const APP: &str = "https://app.example.com";

/// A preflight of `POST /products` from `origin`, as a browser sends it before the request itself.
fn preflight(origin: &str) -> Result<Request<Body>, honig::http::Error> {
    Request::options("/products")
        .header(header::HOST, "localhost")
        .header(header::ORIGIN, origin)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .body(Body::default())
}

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
    // A browser sends the cookie to another site only when the answer allows credentials, and then only for an origin
    // that the answer repeats: `*` does not count. The compression layers sit outside the server, so the server sees
    // the inflated body and `max_body_bytes` counts it.
    let service = tower::ServiceBuilder::new()
        .layer(
            tower_http::cors::CorsLayer::new()
                .allow_origin([HeaderValue::from_static(APP)])
                .allow_credentials(true)
                .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
                .allow_headers([header::CONTENT_TYPE, HeaderName::from_static("x-csrf-token")]),
        )
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(tower_http::decompression::RequestDecompressionLayer::new())
        .service(api::Server::new(Shop::default()).max_body_bytes(1024 * 1024).into_service());

    for origin in [APP, "https://elsewhere.example"] {
        let answer = service.clone().oneshot(preflight(origin)?).await?;
        let headers = answer.headers();
        let repeated = headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_some_and(|allowed| allowed == origin);
        let credentials = headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
        let verdict = if repeated && credentials { "sends" } else { "does not send" };
        println!("preflight: a page on {origin} {verdict} the cookie");
    }

    for len in [100, 3_000_000] {
        let answer = service.clone().oneshot(add_jar(len)?).await?;
        let encoding = answer.headers().get(header::CONTENT_ENCODING).and_then(|value| value.to_str().ok());
        println!("answer:    {} in {}", answer.status(), encoding.unwrap_or("plain text"));
    }
    Ok(())
}
