//! The client of the catalog: we create it, pass parameters, handle each answer, ask for CSV, send a conditional
//! request and follow a link. The shop runs in memory, so the client sends each request straight to its server.

use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The servers of the description, with each variable at its default.
    let described = ops::SERVERS.first().ok_or("no server")?.resolve(&[])?;
    println!("server of the description: {described}");

    // A client needs a transport, a base URL and the credentials of the API. Against a real server the transport is
    // `honig::ReqwestTransport::new()`. Here it is the server of the shop itself.
    let server = api::Server::new(Shop::default()).into_service();
    let client = api::Client::new("", server)?.with_bearer(shop::TOKEN);
    for name in ["Acacia honey", "Clover honey"] {
        let jar = types::JarRequest::new(name);
        client.create_product(jar).await?.into_result()?;
    }

    // `Params::new` accepts the required values. Each optional parameter has a method of its own name.
    let limit = types::ListProductsLimit::try_from(1)?;
    let params = ops::list_products::Params::new().limit(limit);
    let ops::list_products::Response::Ok { body, x_next } = client.list_products(&params).await? else {
        return Err("no page".into());
    };
    println!("first page, limit 1:       {} (next cursor: {})", body[0].name(), x_next.as_deref().unwrap_or("none"));

    // A method returns the `Response` enum of its operation: one variant per declared answer.
    let params = ops::get_product::Params::new(0);
    let ops::get_product::Response::Ok(product) = client.get_product(&params).await? else {
        return Err("no product 0".into());
    };
    println!("product 0:                 {}", product.name());

    // With the `ETag` of the photo we read, the server answers `304` while our copy is current.
    let png = api::Blob::from(vec![0x89, b'P', b'N', b'G']).with_media_type("image/png");
    client.put_product_photo(ops::put_product_photo::Params::new(0, png)).await?.into_result()?;
    let ops::get_product_photo::Response::Ok { etag, .. } = client.get_product_photo(0).await? else {
        return Err("no photo of product 0".into());
    };
    println!("photo of product 0:        ETag {}", etag.as_deref().unwrap_or("none"));
    let photo = ops::get_product_photo::Params::new(0).if_none_match(etag.unwrap_or_default());
    if let ops::get_product_photo::Response::NotModified { .. } = client.get_product_photo(photo).await? {
        println!("photo with its ETag:       304 Not Modified");
    }

    // The catalog exports as JSON or CSV. `media` picks one.
    let export = ops::export_products::Params::new().media_type(ops::export_products::MediaType::Csv);
    if let ops::export_products::OkBody::Csv(csv) = client.export_products(export).await?.into_result()? {
        println!("export as CSV:             {}", csv.lines().collect::<Vec<_>>().join(" | "));
    }

    // A product links to its deletion: the link builds the `Params` of `deleteProduct` from our request.
    let delete = ops::get_product::links::delete_product(&params);
    // `into_result` makes the success `Ok` and each other answer `Err`.
    client.delete_product(&delete).await?.into_result()?;
    println!("delete product {}:          done", delete.product_id);
    match client.delete_product(&delete).await?.into_result() {
        Ok(()) => println!("delete it again:           done"),
        Err(ops::delete_product::ErrorResponse::NotFound(error)) => {
            println!("delete it again:           404 {}", error.message);
        }
        Err(ops::delete_product::ErrorResponse::Forbidden(error)) => {
            println!("delete it again:           403 {}", error.message);
        }
    }

    // Without the async client: `encode_request` returns the request that the client would send.
    let credentials = api::Credentials::new().with_bearer(shop::TOKEN);
    let first = ops::list_products::Params::new();
    let request = ops::list_products::encode_request("https://shop.example.com/api/internal/v1", first, &credentials)?;
    println!("request without sending:   {} {}", request.method(), request.uri());
    Ok(())
}
