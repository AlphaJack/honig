//! The generated client against the server of `main.rs`: it creates a product and fetches it back.

#![expect(clippy::disallowed_methods, reason = "runs the server of the example")]

use shop::Shop;
// ANCHOR: use
use shop::api::internal::{self as api, operations as ops, types};
// ANCHOR_END: use

// ANCHOR: client
// ANCHOR: new-client

/// Connects to the internal API at `base_url` with the bearer token of the staff.
fn connect(base_url: &str) -> Result<api::Client, api::ClientError> {
    let transport = honig::ReqwestTransport::new(base_url)?;
    Ok(api::Client::new(transport).with_bearer(shop::TOKEN))
}
// ANCHOR_END: new-client

// ANCHOR: calls
/// Adds `product` and reads it back by the ID that the server gave it. `None` when the server did not add it.
async fn create_and_read(
    client: &api::Client,
    product: types::ProductRequest,
) -> Result<Option<types::Product>, api::ClientError> {
    let created = client.create_product(ops::create_product::Params::new(product)).await?;
    let ops::create_product::Response::Created(created) = created else { return Ok(None) };
    let id = match created {
        types::Product::Jar(jar) => jar.id,
        types::Product::Course(course) => course.id,
    };
    Ok(match client.get_product(ops::get_product::Params::new(id)).await? {
        ops::get_product::Response::Ok { body, .. } => Some(body),
        ops::get_product::Response::NotFound(_) | ops::get_product::Response::NotModified { .. } => None,
    })
}
// ANCHOR_END: calls

// ANCHOR: pages
/// Every product of the catalog, read `limit` at a time. `None` when the server refuses a page.
async fn every_product(
    client: &api::Client,
    limit: types::ListProductsLimit,
) -> Result<Option<Vec<types::Product>>, api::ClientError> {
    let mut params = ops::list_products::Params { limit: Some(limit), ..ops::list_products::Params::new() };
    let mut products = vec![];
    loop {
        let ops::list_products::Response::Ok { body, x_next } = client.list_products(&params).await? else {
            return Ok(None);
        };
        products.extend(body);
        if x_next.is_none() {
            return Ok(Some(products));
        }
        params.cursor = x_next;
    }
}
// ANCHOR_END: pages
// ANCHOR_END: client

#[tokio::test]
async fn the_client_creates_and_reads_a_product_from_the_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = connect(&base_url).unwrap();
    let course = types::ProductRequest::Course(types::CourseRequest::new("Beekeeping course".to_owned()));
    assert!(create_and_read(&client, course).await.unwrap().is_some());
    let honey = types::ProductRequest::Jar(types::JarRequest::new("Acacia honey".to_owned()));
    let stored = types::Product::Jar(types::Jar::new(1, "Acacia honey".to_owned()));
    assert_eq!(create_and_read(&client, honey).await.unwrap(), Some(stored), "the second product has the ID 1");
}

/// The CSV export has a row per product with its ID. A name is quoted, with its quotes doubled.
#[tokio::test]
async fn the_csv_export_has_the_id_of_each_product() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = connect(&base_url).unwrap();
    let jar = types::ProductRequest::Jar(types::JarRequest::new("Acacia \"raw\" honey".to_owned()));
    create_and_read(&client, jar).await.unwrap();
    let course = types::ProductRequest::Course(types::CourseRequest::new("Beekeeping, day 1".to_owned()));
    create_and_read(&client, course).await.unwrap();
    let params = ops::export_products::Params { media: ops::export_products::Media::Csv };
    let csv = "id,kind,name\n0,jar,\"Acacia \"\"raw\"\" honey\"\n1,course,\"Beekeeping, day 1\"\n";
    let expected = ops::export_products::Response::Ok(ops::export_products::OkBody::Csv(csv.to_owned()));
    assert_eq!(client.export_products(params).await.unwrap(), expected);
}

/// The client reads every page until the server sends no cursor. A cursor that the server never sent is refused.
#[tokio::test]
async fn the_client_follows_the_cursor_to_the_last_page() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = connect(&base_url).unwrap();
    let names = ["Acacia honey", "Chestnut honey", "Linden honey"];
    for name in names {
        create_and_read(&client, types::ProductRequest::Jar(types::JarRequest::new(name.to_owned()))).await.unwrap();
    }
    let first = client.list_products(ops::list_products::Params {
        limit: Some(2.try_into().unwrap()),
        ..ops::list_products::Params::new()
    });
    let ops::list_products::Response::Ok { body, x_next } = first.await.unwrap() else { panic!("no page") };
    assert_eq!((body.len(), x_next.as_deref()), (2, Some("2")), "the first page and the ID it stops before");
    let every = every_product(&client, 2.try_into().unwrap()).await.unwrap().unwrap();
    let read: Vec<_> = every.iter().map(|product| product.name().as_str()).collect();
    assert_eq!(read, names);
    let unknown = ops::list_products::Params { cursor: Some("next".to_owned()), ..ops::list_products::Params::new() };
    assert!(
        matches!(client.list_products(unknown).await, Ok(ops::list_products::Response::Default { status, .. }) if status.as_u16() == 400)
    );
}

/// A deleted product leaves a gap: the next product gets a new ID.
#[tokio::test]
async fn a_deleted_id_is_not_given_again() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = connect(&base_url).unwrap();
    let jar = |name: &str| types::ProductRequest::Jar(types::JarRequest::new(name.to_owned()));
    create_and_read(&client, jar("Acacia honey")).await.unwrap();
    create_and_read(&client, jar("Chestnut honey")).await.unwrap();
    let deleted = client.delete_product(ops::delete_product::Params::new(1)).await.unwrap();
    assert!(matches!(deleted, ops::delete_product::Response::NoContent));
    let stored = types::Product::Jar(types::Jar::new(2, "Linden honey".to_owned()));
    assert_eq!(create_and_read(&client, jar("Linden honey")).await.unwrap(), Some(stored));
    let gone = client.get_product(ops::get_product::Params::new(1)).await.unwrap();
    assert!(matches!(gone, ops::get_product::Response::NotFound(_)));
}

/// The server accepts only the shop's token: a request with another one is refused.
#[tokio::test]
async fn a_wrong_token_is_refused() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = api::Client::new(honig::ReqwestTransport::new(base_url).expect("a base URL")).with_bearer("guess");
    let answer = client.get_product(ops::get_product::Params::new(0)).await;
    assert!(
        matches!(&answer, Err(api::ClientError::UnexpectedStatus { status, .. }) if status.as_u16() == 401),
        "{answer:?}"
    );
}

/// A photo goes up as the image it is and comes back the same, with its version as `ETag`. A replacement that names
/// another version is refused.
#[tokio::test]
async fn a_photo_comes_back_as_it_went_up() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = connect(&base_url).unwrap();
    let honey = types::ProductRequest::Jar(types::JarRequest::new("Acacia honey".to_owned()));
    client.create_product(ops::create_product::Params::new(honey)).await.unwrap();
    let png = || api::Blob::from(vec![0x89, b'P', b'N', b'G']).with_media("image/png");
    let stored = client.put_product_photo(ops::put_product_photo::Params::new(0, png())).await.unwrap();
    assert!(matches!(stored, ops::put_product_photo::Response::NoContent));
    let got = client.get_product_photo(ops::get_product_photo::Params::new(0)).await.unwrap();
    let ops::get_product_photo::Response::Ok { body, etag } = got else { panic!("no photo") };
    assert_eq!((body.media(), etag.as_deref()), (Some("image/png"), Some("\"v1\"")));
    assert_eq!(body.collect().await.unwrap(), [0x89, b'P', b'N', b'G']);
    let stale = ops::put_product_photo::Params {
        if_match: Some("\"v0\"".to_owned()),
        ..ops::put_product_photo::Params::new(0, png())
    };
    let refused = client.put_product_photo(stale).await.unwrap();
    assert!(matches!(refused, ops::put_product_photo::Response::PreconditionFailed));
}

/// A service reads the catalog and cannot add to it.
#[tokio::test]
async fn a_service_reads_and_cannot_add() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default()).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = api::Client::new(honig::ReqwestTransport::new(base_url).unwrap()).with_bearer(shop::SERVICE_TOKEN);
    let honey = types::ProductRequest::Jar(types::JarRequest::new("Acacia honey".to_owned()));
    let refused = client.create_product(ops::create_product::Params::new(honey)).await.unwrap();
    let ops::create_product::Response::Forbidden(error) = refused else { panic!("a service added a product") };
    assert_eq!(error, types::Error::new("the credentials lack some required scopes: `staff`".to_owned()));
    let missing = client.get_product(ops::get_product::Params::new(0)).await.unwrap();
    let ops::get_product::Response::NotFound(error) = missing else { panic!("the product exists") };
    assert_eq!(error, types::Error::new("no such product".to_owned()));
}

/// The shop accepts the bearer token of the staff that it is given and no longer the token of the example.
#[tokio::test]
async fn the_shop_accepts_the_token_it_is_given() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let app = api::Server::new(Shop::default().with_token("s3cret".to_owned())).into_router();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let get = |token: &'static str| {
        let client = api::Client::new(honig::ReqwestTransport::new(&base_url).unwrap()).with_bearer(token);
        async move { client.get_product(ops::get_product::Params::new(0)).await }
    };
    assert!(matches!(get("s3cret").await, Ok(ops::get_product::Response::NotFound(_))));
    assert!(matches!(get(shop::TOKEN).await, Err(api::ClientError::UnexpectedStatus { .. })));
}

/// The first line that `serve` prints, with `SHOP_TOKEN` set to `token` or not set.
fn first_line_of_serve(token: Option<&str>) -> String {
    use std::io::{BufRead, Read};
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_shop"));
    command.args(["--addr", "127.0.0.1:0", "serve"]).env_remove("SHOP_TOKEN");
    command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    if let Some(token) = token {
        command.env("SHOP_TOKEN", token);
    }
    let mut server = command.spawn().unwrap();
    // Open until the server stops: on a closed pipe its next line panics.
    let mut stdout = std::io::BufReader::new(server.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    server.kill().unwrap();
    server.wait().unwrap();
    let mut stderr = String::new();
    server.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    assert!(stderr.is_empty(), "{stderr}");
    line
}

/// Without `SHOP_TOKEN` the server says the token that it accepts. With it the server does not print the token.
#[test]
fn serve_prints_the_token_only_when_none_is_set() {
    assert_eq!(first_line_of_serve(None), "token is 'secret'\n");
    assert!(first_line_of_serve(Some("s3cret")).starts_with("serving the honey shop on "));
}

/// `add` refuses an argument that describes the other kind of product, before it sends anything.
#[test]
fn add_refuses_an_argument_of_the_other_kind() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_shop"))
        .args(["add", "Beekeeping course", "--kind", "course", "--sku", "ACA-0001"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--sku and --raw describe a jar"), "{err}");
}

/// The `productCreated` callback always carries the product that was created.
#[test]
fn the_created_callback_carries_the_product() {
    let course = types::ProductRequest::Course(types::CourseRequest::new("Beekeeping course".to_owned()));
    assert_eq!(ops::product_created::Params::new(course.clone()).body, course);
}
