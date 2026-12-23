//! The generated client against the server of `main.rs`: it creates a product and fetches it back.

#![expect(clippy::disallowed_methods, reason = "runs the server of the example")]

use honig::http::Response;
use shop::Shop;
// ANCHOR: use
use honig::ReqwestTransport;
use shop::api::internal::{self as api, operations as ops, types};
// ANCHOR_END: use

// ANCHOR: client

/// Connects to the internal API at `base_url` with the bearer token of the staff.
fn connect(base_url: &str) -> Result<api::Client, api::ClientError> {
    Ok(api::Client::new(base_url, ReqwestTransport::new())?.with_bearer(shop::TOKEN))
}

// ANCHOR: calls
/// Adds `product` and reads it back by the ID that the server gave it. `None` when the server did not add it.
async fn create_and_read(
    client: &api::Client,
    product: types::ProductRequest,
) -> Result<Option<types::Product>, api::ClientError> {
    let created = client.create_product(product).await?;
    let ops::create_product::Response::Created(created) = created else { return Ok(None) };
    let id = match created {
        types::Product::Jar(jar) => jar.id,
        types::Product::Course(course) => course.id,
    };
    Ok(match client.get_product(id).await? {
        ops::get_product::Response::Ok(product) => Some(product),
        ops::get_product::Response::NotFound(_) => None,
    })
}
// ANCHOR_END: calls

/// Every product of the catalog, read `limit` at a time. `None` when the server refuses a page.
async fn every_product(
    client: &api::Client,
    limit: types::ListProductsLimit,
) -> Result<Option<Vec<types::Product>>, api::ClientError> {
    let mut params = ops::list_products::Params::new().limit(limit);
    let mut products = vec![];
    loop {
        let ops::list_products::Response::Ok { body, x_next } = client.list_products(&params).await? else {
            return Ok(None);
        };
        products.extend(body);
        if x_next.is_none() {
            return Ok(Some(products));
        }
        params = ops::list_products::links::next(&params, x_next);
    }
}
// ANCHOR_END: client

/// Serves `shop` on a free port and returns the base URL of its API.
async fn serve(shop: Shop) -> std::io::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr()?);
    let service = api::Server::new(shop).into_service();
    let router = axum::Router::new().fallback_service(service);
    tokio::spawn(async move { axum::serve(listener, router).await });
    Ok(base_url)
}

#[tokio::test]
async fn the_client_creates_and_reads_a_product_from_the_server() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = connect(&base_url).unwrap();
    let course = types::ProductRequest::from(types::CourseRequest::new("Beekeeping course"));
    assert!(create_and_read(&client, course).await.unwrap().is_some());
    let honey = types::ProductRequest::from(types::JarRequest::new("Acacia honey"));
    let stored = types::Product::from(types::Jar::new(1, "Acacia honey"));
    assert_eq!(create_and_read(&client, honey).await.unwrap(), Some(stored), "the second product has the ID 1");
}

/// The CSV export has a row per product with its ID. A name is quoted, with its quotes doubled.
#[tokio::test]
async fn the_csv_export_has_the_id_of_each_product() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = connect(&base_url).unwrap();
    let jar = types::ProductRequest::from(types::JarRequest::new("Acacia \"raw\" honey"));
    create_and_read(&client, jar).await.unwrap();
    let course = types::ProductRequest::from(types::CourseRequest::new("Beekeeping, day 1"));
    create_and_read(&client, course).await.unwrap();
    let params = ops::export_products::Params::new().media_type(ops::export_products::MediaType::Csv);
    let csv = "id,kind,name\n0,jar,\"Acacia \"\"raw\"\" honey\"\n1,course,\"Beekeeping, day 1\"\n";
    let expected = ops::export_products::Response::Ok(ops::export_products::OkBody::Csv(csv.to_owned()));
    assert_eq!(client.export_products(params).await.unwrap(), expected);
}

/// A name that a spreadsheet would run as a formula is exported as text.
#[tokio::test]
async fn the_csv_export_keeps_a_formula_as_text() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = connect(&base_url).unwrap();
    let formula = types::ProductRequest::from(types::JarRequest::new("=HYPERLINK(\"https://example.com\")"));
    create_and_read(&client, formula).await.unwrap();
    let params = ops::export_products::Params::new().media_type(ops::export_products::MediaType::Csv);
    let csv = "id,kind,name\n0,jar,\"'=HYPERLINK(\"\"https://example.com\"\")\"\n";
    let expected = ops::export_products::Response::Ok(ops::export_products::OkBody::Csv(csv.to_owned()));
    assert_eq!(client.export_products(params).await.unwrap(), expected);
}

/// The client reads every page until the server sends no cursor. A cursor that the server never sent is refused.
#[tokio::test]
async fn the_client_follows_the_cursor_to_the_last_page() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = connect(&base_url).unwrap();
    let names = ["Acacia honey", "Chestnut honey", "Linden honey"];
    for name in names {
        create_and_read(&client, types::ProductRequest::from(types::JarRequest::new(name))).await.unwrap();
    }
    let first = client.list_products(ops::list_products::Params::new().limit(2.try_into().unwrap()));
    let ops::list_products::Response::Ok { body, x_next } = first.await.unwrap() else { panic!("no page") };
    assert_eq!((body.len(), x_next.as_deref()), (2, Some("2")), "the first page and the ID it stops before");
    let every = every_product(&client, 2.try_into().unwrap()).await.unwrap().unwrap();
    let read: Vec<_> = every.iter().map(types::Product::name).collect();
    assert_eq!(read, names);
    let unknown = ops::list_products::Params::new().cursor("next");
    assert!(
        matches!(client.list_products(unknown).await, Ok(ops::list_products::Response::Default { status, .. }) if status.as_u16() == 400)
    );
}

/// A page holds 1 to 100 products. A client of another language can send `limit=0`, and the server refuses it in the
/// shop's `Error`.
#[tokio::test]
async fn the_server_refuses_an_empty_page() {
    let base_url = serve(Shop::default()).await.unwrap();
    let page = |limit: &str| {
        reqwest::Client::new().get(format!("{base_url}/products?limit={limit}")).bearer_auth(shop::TOKEN).send()
    };
    let refused = page("0").await.unwrap();
    let (status, headers) = (refused.status(), refused.headers().clone());
    let mut answer = Response::new(refused.bytes().await.unwrap());
    (*answer.status_mut(), *answer.headers_mut()) = (status, headers);
    let refused = ops::list_products::decode_response(answer).unwrap().into_result();
    let Err(ops::list_products::ErrorResponse::Default { status, body }) = refused else { panic!("{refused:?}") };
    assert_eq!(status.as_u16(), 400);
    assert!(body.message.contains("/query/limit"), "{body:?}");
    assert_eq!(page("1").await.unwrap().status(), 200);
}

/// A deleted product leaves a gap: the next product gets a new ID.
#[tokio::test]
async fn a_deleted_id_is_not_given_again() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = connect(&base_url).unwrap();
    let jar = |name: &str| types::ProductRequest::from(types::JarRequest::new(name));
    create_and_read(&client, jar("Acacia honey")).await.unwrap();
    create_and_read(&client, jar("Chestnut honey")).await.unwrap();
    let deleted = client.delete_product(1).await.unwrap();
    assert!(matches!(deleted, ops::delete_product::Response::NoContent));
    let stored = types::Product::from(types::Jar::new(2, "Linden honey"));
    assert_eq!(create_and_read(&client, jar("Linden honey")).await.unwrap(), Some(stored));
    let gone = client.get_product(1).await.unwrap();
    assert!(matches!(gone, ops::get_product::Response::NotFound(_)));
}

/// The server accepts only the shop's token: a request with another one is refused.
#[tokio::test]
async fn a_wrong_token_is_refused() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = api::Client::new(base_url, ReqwestTransport::new()).unwrap().with_bearer("guess");
    let answer = client.get_product(0).await;
    assert!(
        matches!(&answer, Err(api::ClientError::UnexpectedStatus { status, .. }) if status.as_u16() == 401),
        "{answer:?}"
    );
}

/// A photo goes up as the image it is and comes back the same, with its version as `ETag`. A replacement that names
/// another version is refused.
#[tokio::test]
async fn a_photo_comes_back_as_it_went_up() {
    let base_url = serve(Shop::default()).await.unwrap();
    let client = connect(&base_url).unwrap();
    let honey = types::ProductRequest::from(types::JarRequest::new("Acacia honey"));
    client.create_product(honey).await.unwrap();
    let png = || api::Blob::from(vec![0x89, b'P', b'N', b'G']).with_media_type("image/png");
    let stored = client.put_product_photo(ops::put_product_photo::Params::new(0, png())).await.unwrap();
    assert!(matches!(stored, ops::put_product_photo::Response::NoContent));
    let got = client.get_product_photo(0).await.unwrap();
    let ops::get_product_photo::Response::Ok { body, etag } = got else { panic!("no photo") };
    assert_eq!((body.media_type(), etag.as_deref()), (Some("image/png"), Some("\"v1\"")));
    assert_eq!(body.collect().await.unwrap(), [0x89, b'P', b'N', b'G']);
    let stale = ops::put_product_photo::Params::new(0, png()).if_match("\"v0\"");
    let refused = client.put_product_photo(stale).await.unwrap();
    assert!(matches!(refused, ops::put_product_photo::Response::PreconditionFailed));
}

/// A service reads the catalog and cannot change it.
#[tokio::test]
async fn a_service_reads_and_cannot_write() {
    let base_url = serve(Shop::default().with_service_token("service")).await.unwrap();
    let client = api::Client::new(base_url, ReqwestTransport::new()).unwrap().with_bearer("service");
    let honey = types::ProductRequest::from(types::JarRequest::new("Acacia honey"));
    let refused = client.create_product(honey).await.unwrap();
    let ops::create_product::Response::Forbidden(error) = refused else { panic!("a service added a product") };
    assert_eq!(error, types::Error::new("the credentials lack some required scopes: `staff`"));
    let photo = api::Blob::from(vec![0x89, b'P', b'N', b'G']).with_media_type("image/png");
    let photo = ops::put_product_photo::Params::new(0, photo);
    let ops::delete_product::Response::Forbidden(_) = client.delete_product(0).await.unwrap() else {
        panic!("a service deleted a product")
    };
    let ops::put_product_photo::Response::Forbidden(_) = client.put_product_photo(photo).await.unwrap() else {
        panic!("a service replaced a photo")
    };
    let missing = client.get_product(0).await.unwrap();
    let ops::get_product::Response::NotFound(error) = missing else { panic!("the product exists") };
    assert_eq!(error, types::Error::new("no such product"));
}

/// The shop accepts the bearer token of the staff that it is given, and neither the token of the example nor the token of
/// a service that it was not given.
#[tokio::test]
async fn the_shop_accepts_the_token_it_is_given() {
    let base_url = serve(Shop::default().with_token("s3cret")).await.unwrap();
    let get = |token: &'static str| {
        let client = api::Client::new(&base_url, ReqwestTransport::new()).unwrap().with_bearer(token);
        async move { client.get_product(0).await }
    };
    assert!(matches!(get("s3cret").await, Ok(ops::get_product::Response::NotFound(_))));
    assert!(matches!(get(shop::TOKEN).await, Err(api::ClientError::UnexpectedStatus { .. })));
    assert!(matches!(get("service").await, Err(api::ClientError::UnexpectedStatus { .. })));
}

/// The first line that `serve` prints, with `SHOP_TOKEN` set to `token` or not set.
fn first_line_of_serve(token: Option<&str>) -> std::io::Result<String> {
    use std::io::{BufRead, Read};
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_shop"));
    command.args(["--addr", "127.0.0.1:0", "serve"]).env_remove("SHOP_TOKEN");
    command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    if let Some(token) = token {
        command.env("SHOP_TOKEN", token);
    }
    let mut server = command.spawn()?;
    let piped = || std::io::Error::other("the pipes are set above");
    // Open until the server stops: on a closed pipe its next line panics.
    let mut stdout = std::io::BufReader::new(server.stdout.take().ok_or_else(piped)?);
    let mut line = String::new();
    stdout.read_line(&mut line)?;
    server.kill()?;
    server.wait()?;
    let mut stderr = String::new();
    server.stderr.take().ok_or_else(piped)?.read_to_string(&mut stderr)?;
    assert!(stderr.is_empty(), "{stderr}");
    Ok(line)
}

/// Without `SHOP_TOKEN` the server makes a token of its own and says it. With it the server does not print the token.
#[test]
fn serve_prints_the_token_only_when_none_is_set() {
    let made = |line: String| line.strip_prefix("token is '")?.strip_suffix("'\n").map(str::to_owned);
    let (first, second) = (made(first_line_of_serve(None).unwrap()), made(first_line_of_serve(None).unwrap()));
    assert!(first.as_ref().is_some_and(|token| token.len() == 43 && Some(token) != second.as_ref()), "{first:?}");
    assert!(first_line_of_serve(Some("s3cret")).unwrap().starts_with("serving the honey shop on "));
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
