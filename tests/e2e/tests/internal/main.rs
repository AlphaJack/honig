//! The staff tools and services of the honey shop against its internal API, with the snippets that the book quotes
//! from them.

use honig::__private::new_request;
use honig::Body;
use honig::http::HeaderValue;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use shop::api::internal::{self as api, operations as ops, server::StaffScope, types};
use shop::api::public;
use shop::{Label, Shop};

mod lab;
#[path = "../support/wide_events.rs"]
mod wide_events;

// ANCHOR: device-flow
/// Signs in on another device. The member of the staff opens a page and types the code. Meanwhile this polls until
/// they did. Returns a client that sends their token.
async fn sign_in(client: &api::Client) -> Result<api::Client, api::ClientError> {
    let code = api::oauth::staff::device_start(client, "shop-cli", &[ops::StaffScope::CatalogWrite]).await?;
    println!("Open {} and enter {}", code.verification_uri, code.user_code);
    let mut wait = Duration::from_secs(code.interval);
    loop {
        tokio::time::sleep(wait).await;
        match api::oauth::staff::device_poll(client, "shop-cli", &code).await? {
            api::DevicePoll::Ready(token) => return Ok(client.clone().with_staff(token.access_token)),
            api::DevicePoll::Pending => {}
            api::DevicePoll::SlowDown => wait += Duration::from_secs(5),
        }
    }
}
// ANCHOR_END: device-flow

// ANCHOR: send-items
/// Imports the stock of two honeys as one JSON Lines body.
async fn import(client: &api::Client) -> Result<i32, Box<dyn std::error::Error + Send + Sync>> {
    let lines = vec![
        types::StockLine::builder().sku("ACA-0500").jars(120).build()?,
        types::StockLine::builder().sku("CHE-0250").jars(48).build()?,
    ];
    let params = ops::import_products::Params::new(api::Items::List(lines));
    Ok(client.import_products(params).await?.into_result()?.lines)
}
// ANCHOR_END: send-items

// ANCHOR: send-form
/// Sends a title and a label image as one `multipart/form-data` body. Each property of the schema is one part.
/// The image goes out as `image/png`, the first type that the description lists for it.
async fn label(client: &api::Client, sku: &str, png: Vec<u8>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let body = types::PutLabelBody { title: Some("Acacia honey".to_owned()), image: api::Binary::from(png) };
    let sku = sku.try_into()?;
    client.put_label(ops::put_label::Params::new(sku, body)).await?.into_result()?;
    Ok(())
}
// ANCHOR_END: send-form

/// A CLI whose requests reach `shop` in memory. The device flow goes to the public API of the shop. Once the first
/// poll is pending, the member of the staff `ann` types the user code.
async fn cli(shop: Arc<Shop>) -> api::Client {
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
    api::Client::new(transport)
}

#[tokio::test]
async fn the_staff_signs_in_on_another_device_and_imports_the_stock() {
    let shop = Arc::new(Shop::default().with_poll_interval(0));
    let anonymous = cli(Arc::clone(&shop)).await;
    assert!(import(&anonymous).await.is_err(), "no token yet");
    let client = sign_in(&anonymous).await.unwrap();
    assert_eq!(import(&client).await.unwrap(), 2);
    assert_eq!(shop.stock(), BTreeMap::from([("ACA-0500".to_owned(), 120), ("CHE-0250".to_owned(), 48)]));
}

#[tokio::test]
async fn a_label_arrives_with_its_title_and_its_media_type() {
    let shop = Arc::new(Shop::default().with_poll_interval(0));
    let client = sign_in(&cli(Arc::clone(&shop)).await).await.unwrap();
    label(&client, "ACA-0500", vec![0x89, b'P', b'N', b'G']).await.unwrap();
    let labels = shop.labels();
    let expected = Label { title: Some("Acacia honey".to_owned()), media: Some("image/png".to_owned()) };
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
    api::Server::new(Shop::default()).into_service().handle(req).await.status().as_u16()
}

#[tokio::test]
async fn only_a_verified_certificate_reports_the_stock() {
    let line = r#"{"sku": "ACA-0500", "jars": 7}"#;
    let verified = [("x-client-verify", "SUCCESS"), ("x-client-subject", "CN=warehouse")];
    assert_eq!(report(&verified, line).await, 204);
    assert_eq!(report(&[("x-client-subject", "CN=warehouse")], line).await, 401, "the terminator did not vouch for it");
    assert_eq!(report(&[("authorization", "Bearer write")], line).await, 401, "a token of the staff is no certificate");
    assert_eq!(report(&verified, r#"{"sku": "ACA-0500", "jars": -1}"#).await, 400);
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

/// The page `tutorial-server.md` shows the body, the status and the wide event of a product whose SKU breaks the
/// `pattern`. The duration of the event differs on each run.
#[tokio::test]
async fn the_tutorial_shows_the_answer_to_a_wrong_sku() {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("docs").join("book").join("src");
    let page = std::fs::read_to_string(page.join("tutorial-server.md")).unwrap();
    let mut shown = page.lines().skip_while(|line| !line.starts_with(r#"{"message":"/body/sku"#));
    let (body, status) = (shown.next().unwrap(), shown.next().unwrap());
    let event = page.split("```json\n").nth(1).unwrap().split("```").next().unwrap();
    let mut event: serde_json::Value = serde_json::from_str(event).unwrap();
    let mut req = new_request("POST", "/products".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::from_static("Bearer secret"));
    req.headers_mut().append("content-type", HeaderValue::from_static("application/json"));
    *req.body_mut() = Body::from(r#"{"kind": "jar", "name": "Acacia honey", "sku": "acacia"}"#.as_bytes().to_vec());
    let shop = Shop::default().with_staff_token("secret", "ann", &[StaffScope::CatalogWrite]);
    let (answer, records) = wide_events::recorded(api::Server::new(shop).into_service().handle(req)).await;
    assert_eq!(answer.status().as_str(), status);
    let printed = answer.into_body().collect().await.unwrap();
    assert_eq!(std::str::from_utf8(&printed).unwrap(), body);
    let [record] = records.as_slice() else { panic!("{records:#?}") };
    event["duration_us"] = record["duration_us"].clone();
    assert_eq!(*record, event);
}
