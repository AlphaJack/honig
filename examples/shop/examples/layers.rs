//! The router of `shop::layers` at work: we send it requests and print what each layer does to them.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use shop::Shop;
use shop::layers::{Settings, WRITE, router};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt as _;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // CORS, outside the server: the browser of the web shop may read the answer.
    let shop = router(Arc::new(Shop::default()), Settings::default());
    let products = get("/api/internal/v1/products", "secret").header("origin", "https://shop.example.com");
    let answer = shop.oneshot(products.body(Body::empty())?).await?;
    let origin = answer.headers()["access-control-allow-origin"].to_str()?;
    println!("CORS, the web shop:            {} and may be read by {origin}", answer.status().as_u16());

    // A full server, outside: the queue refuses, and the answer has the error schema of the description.
    let full = router(Arc::new(Shop::default()), Settings { in_flight: 0, ..Settings::default() });
    let products = get("/api/internal/v1/products", "secret").body(Body::empty())?;
    println!("no room for one more request:  {}", shown(full.oneshot(products)).await?);

    // The rate limit, inside: a write costs 5, a query 1. One more query is over the limit of 6.
    let shop = Shop::default().with_service_token("service".to_owned());
    let limited = router(Arc::new(shop), Settings { per_minute: WRITE + 1, ..Settings::default() });
    let jar = Request::post("/api/internal/v1/products")
        .header("authorization", "Bearer secret")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"kind": "jar", "name": "Acacia honey"}"#))?;
    println!("staff writes, cost 5 of 6:     {}", shown(limited.clone().oneshot(jar)).await?);
    let reads = [
        ("staff reads, cost 6 of 6:", "secret"),
        ("staff reads, cost 7 of 6:", "secret"),
        ("service reads, cost 1 of 6:", "service"),
    ];
    for (label, key) in reads {
        let list = get("/api/internal/v1/products", key).body(Body::empty())?;
        println!("{label:<30} {}", shown(limited.clone().oneshot(list)).await?);
    }

    // Behind the proxy `10.0.0.1` each client has its own count, by the address that the proxy forwarded.
    let proxy = [10, 0, 0, 1];
    let settings = Settings { per_minute: WRITE, proxies: vec![proxy.into()], ..Settings::default() };
    let behind = router(Arc::new(Shop::default().with_proxy_secret("proxy-secret".to_owned())), settings);
    let clients = [("203.0.113.7", "cost 5 of 5"), ("203.0.113.7", "cost 10 of 5"), ("203.0.113.8", "cost 5 of 5")];
    for (client, cost) in clients {
        let mut stock = Request::post("/api/internal/v1/stock")
            .header("x-proxy-secret", "proxy-secret")
            .header("x-client-verify", "SUCCESS")
            .header("x-client-subject", "warehouse")
            .header("x-forwarded-for", client)
            .header("content-type", "application/json")
            .body(Body::from(r#"{"sku": "ACA-0500", "jars": 3}"#))?;
        stock.extensions_mut().insert(ConnectInfo(SocketAddr::from((proxy, 4000))));
        println!("{:<30} {}", format!("{client}, {cost}:"), shown(behind.clone().oneshot(stock)).await?);
    }
    Ok(())
}

/// A `GET` of `path` with the bearer token `key`.
fn get(path: &str, key: &str) -> axum::http::request::Builder {
    Request::get(path).header("authorization", format!("Bearer {key}"))
}

/// The status, the `Retry-After` header if any and the body of an answer.
async fn shown(
    answer: impl Future<Output = Result<axum::response::Response, std::convert::Infallible>>,
) -> Result<String, Box<dyn std::error::Error>> {
    let answer = answer.await?;
    let status = answer.status().as_u16();
    let retry = answer.headers().get("retry-after").and_then(|after| after.to_str().ok());
    let retry = retry.map(|after| format!(" (Retry-After: {after})"));
    let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await?;
    Ok(format!("{status}{} {}", retry.unwrap_or_default(), String::from_utf8_lossy(&body)).trim_end().to_owned())
}
