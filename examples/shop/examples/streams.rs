//! Files and streams: we upload a photo and download it again, send a label as a form, import the stock as JSON Lines
//! and read the live feed of the catalog. The shop runs in memory, so the client sends each request straight to it.

use futures_util::StreamExt as _;
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};

#[tokio::main]
async fn main() -> Result<(), api::ClientError> {
    // The member of the staff `ann` signed in on another device. Their token may write the catalog.
    let shop = Shop::default().with_staff_token("ann-token", "ann", &[ops::StaffScope::CatalogWrite]);
    let server = api::Server::new(shop).into_service();
    let client = api::Client::new("", server)?.with_bearer(shop::TOKEN).with_staff("ann-token");

    // The feed sends each change from the moment we subscribe, so we subscribe first.
    let api::Streamed::Stream(feed) = client.stream_product_events().await? else {
        return Ok(()); // the declared `204`: the feed has ended
    };
    let mut feed = feed.no_reconnect();

    let honey = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").build()?;
    let product = client.create_product(ops::create_product::Params::new(honey.into())).await?.into_result()?;
    let id = product.id();

    // A binary body is an `api::Blob`. This one streams two chunks, so the request goes out chunked. The description
    // accepts any `image/*`, so the blob states which image it is.
    let chunks = futures_util::stream::iter([b"\x89PNG".to_vec(), b" a jar of acacia honey".to_vec()]);
    let photo = api::Blob::stream(chunks).with_media("image/png");
    client.put_product_photo(ops::put_product_photo::Params::new(id, photo)).await?.into_result()?;
    println!("uploaded:   the photo of product {id}");

    // `_stream` returns before the body arrives. A `Blob` is a `Stream` of its chunks.
    let ops::get_product_photo::Response::Ok { body, .. } =
        client.get_product_photo_stream(ops::get_product_photo::Params::new(id)).await?
    else {
        return Ok(());
    };
    let media = body.media().unwrap_or("unknown").to_owned();
    let mut body = body;
    let mut bytes = 0;
    while let Some(chunk) = body.next().await {
        bytes += chunk?.len();
    }
    println!("downloaded: {bytes} bytes of {media}");

    // A `multipart/form-data` body is a struct with one field per part. A file part is an `api::Binary`.
    let image = api::Binary::from(b"PNG".to_vec());
    let label = types::PutLabelBody { title: Some("Acacia honey".to_owned()), image };
    client.put_label(ops::put_label::Params::new("ACA-0042".try_into()?, label)).await?.into_result()?;
    println!("labelled:   ACA-0042");

    // A JSON Lines body is an `api::Items`: here a list in memory.
    let lines = vec![
        types::StockLine::builder().sku("ACA-0500").jars(120).build()?,
        types::StockLine::builder().sku("CHE-0250").jars(48).build()?,
    ];
    let imported = client.import_products(ops::import_products::Params::new(api::Items::from(lines))).await?;
    println!("imported:   {} lines", imported.into_result()?.lines);

    // The feed sent the product we created as a server-sent event.
    if let Some(event) = feed.recv().await {
        let event = event?;
        println!("feed:       {} {}", event.event.as_str(), event.product.name());
    }
    Ok(())
}
