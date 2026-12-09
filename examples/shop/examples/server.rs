//! What the server does around the handlers of the shop: we send it plain HTTP requests, some of them wrong, and print
//! each answer. The server runs in memory, with no network and no framework.

use honig::http::Method;
use shop::Shop;
use shop::api::internal as api;
use shop::demo::{request, shown};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = api::Server::new(Shop::default()).into_service();
    let staff = format!("Bearer {}", shop::TOKEN);
    let json = [("authorization", staff.as_str()), ("content-type", "application/json")];

    // A valid body reaches the handler, which answers `201` with the product.
    let created = request(Method::POST, "/products", &json, r#"{"kind": "jar", "name": "Acacia honey"}"#)?;
    let answer = server.handle(created).await;
    println!("created:   {}", shown(answer).await?);
    // An invalid value never does: the server answers `400` with a pointer to it.
    let clover = r#"{"kind": "jar", "name": "Clover honey", "sku": "clover"}"#;
    let invalid = request(Method::POST, "/products", &json, clover)?;
    let answer = server.handle(invalid).await;
    println!("invalid:   {}", shown(answer).await?);
    // A media type that the operation does not declare: `415`.
    let xml = [("authorization", staff.as_str()), ("content-type", "application/xml")];
    let answer = server.handle(request(Method::POST, "/products", &xml, "<jar/>")?).await;
    println!("xml:       {}", shown(answer).await?);

    // The export answers in the type that `Accept` prefers, and `406` when it matches none.
    for (label, accept) in [("csv:", "text/csv"), ("pdf:", "application/pdf")] {
        let export = request(Method::GET, "/products/export", &[("authorization", &staff), ("accept", accept)], "")?;
        let answer = server.handle(export).await;
        println!("{label:<10} {}", shown(answer).await?);
    }

    // The photo handler sets an `ETag`. A client that already has that version gets `304`, with no body.
    let png = [("authorization", staff.as_str()), ("content-type", "image/png")];
    let answer = server.handle(request(Method::PUT, "/products/0/photo", &png, "PNG")?).await;
    println!("photo:     {}", shown(answer).await?);
    let current = [("authorization", staff.as_str()), ("if-none-match", "\"v1\"")];
    let answer = server.handle(request(Method::GET, "/products/0/photo", &current, "")?).await;
    println!("again:     {}", shown(answer).await?);

    // A path that the description does not have, and a request without credentials.
    let answer = server.handle(request(Method::GET, "/nowhere", &[], "")?).await;
    println!("nowhere:   {}", shown(answer).await?);
    let answer = server.handle(request(Method::GET, "/products", &[], "")?).await;
    println!("anonymous: {}", shown(answer).await?);
    Ok(())
}
