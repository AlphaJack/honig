//! OAuth2 on the client: the device flow and a token source.

use honig::Credential;
use honig::Operation as _;
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
use shop::api::public;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The public API of the shop is the authorization server of the staff. A client sends the device flow through
    // its transport, so this one goes there.
    let shop = Arc::new(Shop::default().with_poll_interval(1));
    let authorization = api::Client::new("", public::Server::new(Arc::clone(&shop)).into_service())?;
    let client = api::Client::new("", api::Server::new(Arc::clone(&shop)).into_service())?;

    // The tool shows a code. Here the shop approves it for ann, who would type it on another device.
    let app = api::OAuthClient::new("shop-cli");
    let code = api::oauth::staff::exchange_device_code(&authorization, &app, &[ops::StaffScope::CatalogWrite]).await?;
    println!("open:     {} and enter the code", code.verification_uri);
    let typed = shop.approve_device(&code.user_code, "ann");
    println!("typed:    {}", if matches!(typed, Ok(true)) { "ann agreed" } else { "no such code" });
    let token = api::oauth::staff::exchange_device_access_token(&authorization, &app, &code).await?;

    // The setter of the scheme gives the token to a client.
    let staff = client.clone().with_staff(token.access_token);
    let stock = vec![types::builders::StockLine { sku: "ACA-0500", jars: 120 }.build()?];
    let imported = staff.import_products(stock).await?;
    println!("imported: {} line as ann", imported.into_result()?.lines);

    // A token source gets the operation before each request, so each operation can send its own token.
    let source = |operation: ops::Operation| async move {
        println!("source:   a token for {}", operation.name());
        Ok(shop::TOKEN.to_owned())
    };
    let sourced = client.with_bearer(Credential::source(source));
    sourced.list_products(ops::list_products::Params::new()).await?.into_result()?;
    sourced.export_products(ops::export_products::Params::new()).await?.into_result()?;
    Ok(())
}
