//! A list page by page: the catalog sends a page and the cursor of the next one, and the client sends the cursor back
//! until there is none. The shop runs in memory, with five products.

use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = api::Server::new(Shop::default()).into_service();
    let client = api::Client::new("", server)?.with_bearer(shop::TOKEN);
    for name in ["Acacia", "Buckwheat", "Chestnut", "Clover", "Heather"] {
        let jar = types::JarRequest::new(format!("{name} honey"));
        client.create_product(ops::create_product::Params::new(jar.into())).await?.into_result()?;
    }

    // Two products a page. The link `next` builds the parameters of the next call from this call and its `X-Next`.
    let mut params = ops::list_products::Params::new().limit(types::ListProductsLimit::try_from(2)?);
    loop {
        let ops::list_products::Response::Ok { body, x_next } = client.list_products(&params).await? else {
            return Err("the server refused a page".into());
        };
        let names: Vec<&str> = body.iter().map(|product| product.name().as_str()).collect();
        println!("page:   {} (next: {})", names.join(", "), x_next.as_deref().unwrap_or("none"));
        if x_next.is_none() {
            break;
        }
        params = ops::list_products::links::next(&params, x_next);
    }

    // A cursor that the server never sent gets a `400`.
    let forged = client.list_products(ops::list_products::Params::new().cursor("abc")).await?;
    if let ops::list_products::Response::Default { status, body } = forged {
        println!("forged: {} {}", status.as_u16(), body.message);
    }
    Ok(())
}
