//! The staff tools and services of the honey shop against its internal API.

use honig::__private::new_request;
use honig::Body;
use honig::http::HeaderValue;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use shop::api::internal::{
    self as api,
    operations::{self as ops, StaffScope},
    types,
};
use shop::api::public;
use shop::{Label, Shop};

mod lab;

/// Signs in on another device. The member of the staff opens a page and types the code. Meanwhile
/// `exchange_device_access_token` polls until they did. Returns a client that sends their token.
async fn sign_in(client: &api::Client) -> Result<api::Client, api::ClientError> {
    let app = api::OAuthClient::new("shop-cli");
    let code = api::oauth::staff::exchange_device_code(client, &app, &[StaffScope::CatalogWrite]).await?;
    println!("Open {} and enter {}", code.verification_uri, code.user_code);
    let token = api::oauth::staff::exchange_device_access_token(client, &app, &code).await?;
    Ok(client.clone().with_staff(token.access_token))
}

/// Imports the stock of two honeys as one JSON Lines body.
async fn import(client: &api::Client) -> Result<i32, api::ClientError> {
    let lines = vec![
        types::builders::StockLine { sku: "ACA-0500", jars: 120 }.build()?,
        types::builders::StockLine { sku: "CHE-0250", jars: 48 }.build()?,
    ];
    let params = ops::import_products::Params::new(api::Items::from(lines));
    Ok(client.import_products(params).await?.into_result()?.lines)
}

/// Sends a title and a label image as one `multipart/form-data` body. Each property of the schema is one part.
/// The image goes out as `image/png`, the first type that the description lists for it.
async fn label(client: &api::Client, sku: &str, png: Vec<u8>) -> Result<(), api::ClientError> {
    let body = types::builders::PutLabelBody { image: png }.title("Acacia honey").build();
    let sku = sku.try_into()?;
    client.put_label(ops::put_label::Params::new(sku, body)).await?.into_result()?;
    Ok(())
}

/// A CLI whose requests reach `shop` in memory. The device flow goes to the public API of the shop. Once the first
/// poll is pending, the member of the staff `ann` types the user code.
fn cli(shop: Arc<Shop>) -> api::Client {
    let internal_service = api::Server::new(Arc::clone(&shop)).into_service();
    let public_service = public::Server::new(Arc::clone(&shop)).into_service();
    let typed = Arc::new(AtomicBool::new(false));
    let user_code = Arc::new(std::sync::Mutex::new(None::<String>));
    let transport = tower::service_fn(move |req: api::Request| {
        let path = req.uri().path().to_owned();
        let answered =
            if path.starts_with("/api/v1/") { public_service.handle(req) } else { internal_service.handle(req) };
        let (shop, typed, user_code) = (Arc::clone(&shop), Arc::clone(&typed), Arc::clone(&user_code));
        async move {
            let resp = answered.await;
            if path == "/api/v1/oauth/device" {
                let code: serde_json::Value = serde_json::from_slice(resp.body().bytes()).unwrap();
                *user_code.lock().unwrap() = code["user_code"].as_str().map(str::to_owned);
            } else if path == "/api/v1/oauth/token" && !typed.swap(true, Ordering::Relaxed) {
                let code = user_code.lock().unwrap().clone().unwrap();
                assert!(shop.approve_device(&code, "ann").unwrap());
            }
            Ok::<_, std::convert::Infallible>(resp)
        }
    });
    api::Client::new("", transport).unwrap()
}

#[tokio::test]
async fn the_staff_signs_in_on_another_device_and_imports_the_stock() {
    let shop = Arc::new(Shop::default().with_poll_interval(0));
    let anonymous = cli(Arc::clone(&shop));
    assert!(import(&anonymous).await.is_err(), "no token yet");
    let client = sign_in(&anonymous).await.unwrap();
    assert_eq!(import(&client).await.unwrap(), 2);
    assert_eq!(shop.stock(), BTreeMap::from([("ACA-0500".to_owned(), 120), ("CHE-0250".to_owned(), 48)]));
}

#[tokio::test]
async fn a_label_arrives_with_its_title_and_its_media_type() {
    let shop = Arc::new(Shop::default().with_poll_interval(0));
    let client = sign_in(&cli(Arc::clone(&shop))).await.unwrap();
    label(&client, "ACA-0500", vec![0x89, b'P', b'N', b'G']).await.unwrap();
    let labels = shop.labels();
    let expected = Label { title: Some("Acacia honey".to_owned()), media_type: Some("image/png".to_owned()) };
    assert_eq!(labels, BTreeMap::from([("ACA-0500".to_owned(), expected)]));
    assert!(label(&client, "acacia", vec![]).await.is_err(), "the SKU is checked before anything is sent");
}

async fn report(headers: &[(&'static str, &'static str)], body: &'static str) -> u16 {
    let mut req = new_request("POST", "/stock".to_owned(), vec![]).unwrap();
    for (name, value) in headers {
        req.headers_mut().append(*name, HeaderValue::from_static(value));
    }
    req.headers_mut().append("content-type", HeaderValue::from_static("application/json"));
    *req.body_mut() = Body::from(body.as_bytes().to_vec());
    let shop = Shop::default().with_proxy_secret("proxy-secret".to_owned());
    api::Server::new(shop).into_service().handle(req).await.status().as_u16()
}

#[tokio::test]
async fn only_a_verified_certificate_reports_the_stock() {
    let line = r#"{"sku": "ACA-0500", "jars": 7}"#;
    let self_verified = [("x-client-verify", "SUCCESS"), ("x-client-subject", "CN=warehouse")];
    let verified = |secret| [("x-proxy-secret", secret), self_verified[0], self_verified[1]];
    assert_eq!(report(&verified("proxy-secret"), line).await, 204);
    assert_eq!(report(&self_verified, line).await, 401, "a client vouched for itself, without the secret of the proxy");
    assert_eq!(report(&verified("guess"), line).await, 401, "a client guessed the secret of the proxy");
    assert_eq!(report(&[("x-client-subject", "CN=warehouse")], line).await, 401, "the terminator did not vouch for it");
    assert_eq!(report(&[("authorization", "Bearer write")], line).await, 401, "a token of the staff is no certificate");
    assert_eq!(report(&verified("proxy-secret"), r#"{"sku": "ACA-0500", "jars": -1}"#).await, 400);
}

#[tokio::test]
async fn a_token_without_the_scope_cannot_import() {
    let mut req = new_request("POST", "/products/import".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::from_static("Bearer read"));
    req.headers_mut().append("content-type", HeaderValue::from_static("application/jsonl"));
    let shop = Shop::default().with_staff_token("read", "ann", &[StaffScope::CatalogRead]);
    let refused = api::Server::new(shop).into_service().handle(req).await;
    assert_eq!(refused.status(), 403);
}

/// A call whose operation takes one required value accepts the value itself: a path parameter, a branch of a union
/// body or the items of a streamed body.
#[tokio::test]
async fn a_call_with_one_required_value_takes_the_value() {
    let shop = Arc::new(Shop::default().with_poll_interval(0));
    let client = sign_in(&cli(Arc::clone(&shop))).await.unwrap().with_bearer(shop::TOKEN);
    let created = client.create_product(types::JarRequest::new("Acacia honey")).await.unwrap().into_result().unwrap();
    let found = client.get_product(created.id()).await.unwrap().into_result().unwrap();
    assert_eq!(found.id(), created.id());
    let line = types::builders::StockLine { sku: "ACA-0500", jars: 120 }.build().unwrap();
    assert_eq!(client.import_products(vec![line]).await.unwrap().into_result().unwrap().lines, 1);
}
