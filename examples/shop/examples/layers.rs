//! The router of `shop::layers` at work: we send it requests and print what each layer does to them.

use axum::extract::ConnectInfo;
use honig::http::Method;
use shop::Shop;
use shop::demo::{request, shown};
use shop::layers::{Settings, WRITE, router};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt as _;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let staff = [("authorization", "Bearer secret")];
    // CORS, outside the server: the browser of the web shop may read the answer.
    let shop = router(Arc::new(Shop::default()), Settings::default());
    let origin = [("authorization", "Bearer secret"), ("origin", "https://shop.example.com")];
    let answer = shop.oneshot(request(Method::GET, "/api/internal/v1/products", &origin, "")?).await?;
    let origin = answer.headers()["access-control-allow-origin"].to_str()?;
    println!("CORS, the web shop:            {} and may be read by {origin}", answer.status().as_u16());

    // A full server, outside: the queue refuses, and the answer has the error schema of the description.
    let full = router(Arc::new(Shop::default()), Settings { in_flight: 0, ..Settings::default() });
    let answer = full.oneshot(request(Method::GET, "/api/internal/v1/products", &staff, "")?).await?;
    println!("no room for one more request:  {}", shown(answer).await?);

    // The rate limit, inside: a write costs 5, a query 1. One more query is over the limit of 6.
    let shop = Shop::default().with_service_token("service".to_owned());
    let limited = router(Arc::new(shop), Settings { per_minute: WRITE + 1, ..Settings::default() });
    let json = [("authorization", "Bearer secret"), ("content-type", "application/json")];
    let jar = request(Method::POST, "/api/internal/v1/products", &json, r#"{"kind": "jar", "name": "Acacia honey"}"#)?;
    let answer = limited.clone().oneshot(jar).await?;
    println!("staff writes, cost 5 of 6:     {}", shown(answer).await?);
    let reads = [
        ("staff reads, cost 6 of 6:", "Bearer secret"),
        ("staff reads, cost 7 of 6:", "Bearer secret"),
        ("service reads, cost 1 of 6:", "Bearer service"),
    ];
    for (label, token) in reads {
        let list = request(Method::GET, "/api/internal/v1/products", &[("authorization", token)], "")?;
        let answer = limited.clone().oneshot(list).await?;
        println!("{label:<30} {}", shown(answer).await?);
    }

    // Behind the proxy `10.0.0.1` each client has its own count, by the address that the proxy forwarded.
    let proxy = [10, 0, 0, 1];
    let settings = Settings { per_minute: WRITE, proxies: vec![proxy.into()], ..Settings::default() };
    let behind = router(Arc::new(Shop::default().with_proxy_secret("proxy-secret".to_owned())), settings);
    let clients = [("203.0.113.7", "cost 5 of 5"), ("203.0.113.7", "cost 10 of 5"), ("203.0.113.8", "cost 5 of 5")];
    for (client, cost) in clients {
        let headers = [
            ("x-proxy-secret", "proxy-secret"),
            ("x-client-verify", "SUCCESS"),
            ("x-client-subject", "warehouse"),
            ("x-forwarded-for", client),
            ("content-type", "application/json"),
        ];
        let mut stock = request(Method::POST, "/api/internal/v1/stock", &headers, r#"{"sku": "ACA-0500", "jars": 3}"#)?;
        stock.extensions_mut().insert(ConnectInfo(SocketAddr::from((proxy, 4000))));
        let answer = behind.clone().oneshot(stock).await?;
        println!("{:<30} {}", format!("{client}, {cost}:"), shown(answer).await?);
    }
    Ok(())
}
