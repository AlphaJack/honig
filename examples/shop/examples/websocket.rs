//! The live catalog: a staff tool opens a WebSocket beside the HTTP API, looks up a product and gets each change to
//! the catalog as it happens.

use honig::ReqwestTransport;
use honig::websocket::HyperUpgrades;
use hyper_util::rt::TokioExecutor;
use shop::api::internal::{self as api, types};
use shop::{Shop, demo};

/// The name of the product that a lookup found, or `none`.
fn named(found: &types::Found) -> &str {
    found.product.as_ref().map_or("none", |product| product.name())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // After `101 Switching Protocols` hyper hands over the connection: `HyperUpgrades` gives its bytes to the socket.
    let server = api::Server::new(Shop::default()).into_service();
    let router = axum::Router::new().fallback_service(HyperUpgrades::new(server, TokioExecutor::new()));
    let addr = demo::serve(router).await?;
    let base = format!("http://{addr}");

    // Without a token the client does not send the handshake: the shop would refuse it, as it refuses a request.
    if let Err(refused) = api::Client::new(base.as_str(), ReqwestTransport::new())?.open_catalog().await {
        println!("without a token:  {refused}");
    }

    // The handshake carries the token as a request does, and so does each reconnect.
    let client = api::Client::new(base.as_str(), ReqwestTransport::new())?.with_bearer(shop::TOKEN);
    let mut live = client.open_catalog().await?;

    // `look_up_product` sends a lookup and waits for its reply on the same connection.
    let found = live.look_up_product(&types::Lookup::new(0)).await?;
    println!("lookup of 0:      {}", named(&found));

    // A product created over HTTP reaches the socket as a push.
    client.create_product(types::JarRequest::new("Acacia honey")).await?.into_result()?;
    if let Some(Ok(types::CatalogServerMessage::ProductEvent(change))) = live.recv().await {
        println!("pushed:           {} {}", change.event, change.product.name());
    }
    let found = live.look_up_product(&types::Lookup::new(0)).await?;
    println!("lookup of 0:      {}", named(&found));
    Ok(())
}
