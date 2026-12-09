//! What the server does around the handlers of the shop: we send it plain HTTP requests, some of them wrong, and print
//! each answer. The server runs in memory, with no network and no framework.

use honig::Body;
use honig::http::{Error, Method, Request};
use shop::Shop;
use shop::api::internal as api;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let server = api::Server::new(Shop::default()).into_service();
    let staff = format!("Bearer {}", shop::TOKEN);
    let json = [("authorization", staff.as_str()), ("content-type", "application/json")];

    // A valid body reaches the handler, which answers `201` with the product.
    let created = request(Method::POST, "/products", &json, r#"{"kind": "jar", "name": "Acacia honey"}"#)?;
    println!("created:   {}", shown(server.handle(created)).await);
    // An invalid value never does: the server answers `400` with a pointer to it.
    let clover = r#"{"kind": "jar", "name": "Clover honey", "sku": "clover"}"#;
    let invalid = request(Method::POST, "/products", &json, clover)?;
    println!("invalid:   {}", shown(server.handle(invalid)).await);
    // A media type that the operation does not declare: `415`.
    let xml = [("authorization", staff.as_str()), ("content-type", "application/xml")];
    println!("xml:       {}", shown(server.handle(request(Method::POST, "/products", &xml, "<jar/>")?)).await);

    // The export answers in the type that `Accept` prefers, and `406` when it matches none.
    for (label, accept) in [("csv:", "text/csv"), ("pdf:", "application/pdf")] {
        let export = request(Method::GET, "/products/export", &[("authorization", &staff), ("accept", accept)], "")?;
        println!("{label:<10} {}", shown(server.handle(export)).await);
    }

    // The photo handler sets an `ETag`. A client that already has that version gets `304`, with no body.
    let png = [("authorization", staff.as_str()), ("content-type", "image/png")];
    println!("photo:     {}", shown(server.handle(request(Method::PUT, "/products/0/photo", &png, "PNG")?)).await);
    let current = [("authorization", staff.as_str()), ("if-none-match", "\"v1\"")];
    println!("again:     {}", shown(server.handle(request(Method::GET, "/products/0/photo", &current, "")?)).await);

    // A path that the description does not have, and a request without credentials.
    println!("nowhere:   {}", shown(server.handle(request(Method::GET, "/nowhere", &[], "")?)).await);
    println!("anonymous: {}", shown(server.handle(request(Method::GET, "/products", &[], "")?)).await);
    Ok(())
}

/// A request with these headers and this body.
fn request(method: Method, path: &str, headers: &[(&str, &str)], body: &'static str) -> Result<Request<Body>, Error> {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::new(body))
}

/// The status and the body of an answer, on one line.
async fn shown(answer: impl Future<Output = honig::Response>) -> String {
    let answer = answer.await;
    let body = String::from_utf8_lossy(answer.body().bytes()).trim_end().replace('\n', " | ");
    format!("{} {body}", answer.status().as_u16()).trim_end().to_owned()
}
