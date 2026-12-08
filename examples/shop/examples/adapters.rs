//! Adapters: we serve the shop with axum beside a route of our own, call it with a `reqwest` client of our own that
//! gives each request an ID, and call it again with ureq, without an async runtime.

use honig::http::HeaderValue;
use honig::{ReqwestTransport, UreqTransport};
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A transport is any tower `Service`, so tower's layers wrap one. This one gives every request an ID of its own.
fn request_id() -> tower::util::MapRequestLayer<fn(api::Request) -> api::Request> {
    tower::util::MapRequestLayer::new(|mut req: api::Request| {
        static SENT: AtomicU64 = AtomicU64::new(1);
        let id = format!("req-{}", SENT.fetch_add(1, Ordering::Relaxed));
        req.headers_mut().insert("x-request-id", HeaderValue::try_from(id).expect("the ID is ASCII"));
        req
    })
}

/// The client of the catalog. It gives up on a connection after ten seconds and on a response that sends nothing for
/// thirty. That is longer than the fifteen seconds between the heartbeats of an event stream: a total timeout would end
/// each stream too. It says which program sends its requests and gives each a request ID.
fn client(base_url: &str) -> Result<api::Client, Box<dyn std::error::Error>> {
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .user_agent("shop-cli")
        .build()?;
    let transport = tower::ServiceBuilder::new().layer(request_id()).service(ReqwestTransport::with_client(http));
    Ok(api::Client::new(base_url, transport)?.with_bearer(shop::TOKEN))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The API is the fallback of the router, so it answers at the root. A route of our own wins over it. The layer
    // prints the request ID of each request that arrives.
    let shop = api::Server::new(Shop::default()).into_service();
    let router = axum::Router::new()
        .route("/health", axum::routing::get(|| async { "ok" }))
        .fallback_service(shop)
        .layer(tower::util::MapRequestLayer::new(|req: axum::extract::Request| {
            let id = req.headers().get("x-request-id").and_then(|id| id.to_str().ok()).unwrap_or("none");
            println!("server:   {} {} ({id})", req.method(), req.uri().path());
            req
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(axum::serve(listener, router).into_future());

    let health = reqwest::get(format!("{base_url}/health")).await?.text().await?;
    println!("health:   {health}");

    let client = client(&base_url)?;
    let jar = types::JarRequest::new("Acacia honey");
    let created = client.create_product(ops::create_product::Params::new(jar.into())).await?.into_result()?;
    println!("created:  {} has the id {}", created.name(), created.id());

    // ureq blocks, so it runs on a thread of its own. `block_on` waits for the call with no async runtime.
    let listed = tokio::task::spawn_blocking(move || -> Result<_, api::ClientError> {
        let client = api::Client::new(&base_url, UreqTransport::new())?.with_bearer(shop::TOKEN);
        Ok(honig::block_on(client.list_products(ops::list_products::Params::new()))?.into_result()?)
    });
    let ops::list_products::Success { body, .. } = listed.await??;
    println!("blocking: {} product", body.len());
    Ok(())
}
