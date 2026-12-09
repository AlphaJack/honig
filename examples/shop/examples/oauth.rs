//! OAuth2 on the client: a member of the staff signs in to a command line tool with the device flow, then a token
//! source picks a token per operation. The shop runs in memory: its public API is the authorization server.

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

    // The tool shows a code. The member of the staff types it on another device, and `exchange_device_access_token`
    // polls until they did.
    let app = api::OAuthClient::new("shop-cli");
    let code = api::oauth::staff::exchange_device_code(&authorization, &app, &[ops::StaffScope::CatalogWrite]).await?;
    println!("open:     {} and enter the code", code.verification_uri);
    let typed = shop.approve_device(&code.user_code, "ann");
    println!("typed:    {}", if matches!(typed, Ok(true)) { "ann agreed" } else { "no such code" });
    let token = api::oauth::staff::exchange_device_access_token(&authorization, &app, &code).await?;

    // The setter of the scheme gives the token to a client.
    let staff = client.clone().with_staff(token.access_token);
    let stock = vec![types::StockLine::builder().sku("ACA-0500").jars(120).build()?];
    let imported = staff.import_products(ops::import_products::Params::new(api::Items::from(stock))).await?;
    println!("imported: {} line as ann", imported.into_result()?.lines);

    // A token source gets the operation before each request, so each operation can send its own token.
    let source = |operation: ops::Operation| async move {
        println!("source:   a token for {}", operation.name());
        Ok::<_, api::ClientError>(shop::TOKEN.to_owned())
    };
    let sourced = client.with_bearer(honig::Credential::source(source));
    sourced.list_products(ops::list_products::Params::new()).await?.into_result()?;
    sourced.export_products(ops::export_products::Params::default()).await?.into_result()?;
    Ok(())
}
