//! The back office of the honey shop, with the snippets that the book quotes from it.

use honig::http::StatusCode;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use e2e::v32_backoffice::api::{self, operations as ops, server::StaffScope, types};

#[derive(Default)]
struct BackOffice {
    /// The jars in stock of each SKU.
    stock: Mutex<BTreeMap<String, i32>>,
    /// The label of each SKU.
    labels: Mutex<BTreeMap<String, Label>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Label {
    title: Option<String>,
    media: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, api::ApiError> {
    mutex.lock().map_err(|_| api::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "the back office is unavailable"))
}

impl api::Api for BackOffice {
    type Staff = String;
    type Warehouse = String;

    /// The token is called after what it may do.
    async fn verify_staff(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, StaffScope>>, api::ApiError> {
        let scopes = match token {
            "write" => vec![StaffScope::CatalogRead, StaffScope::CatalogWrite],
            "read" => vec![StaffScope::CatalogRead],
            _ => return Ok(None),
        };
        Ok(Some(api::Granted { value: "ann".to_owned(), scopes }))
    }

    // ANCHOR: verify-cert
    /// The TLS terminator in front verified the certificate. It says so in headers that it sets itself. The subject of
    /// the certificate is who sent the request.
    async fn verify_warehouse(&self, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
        let verified = header("x-client-verify") == Some("SUCCESS");
        Ok(header("x-client-subject").filter(|_| verified).map(str::to_owned))
    }
    // ANCHOR_END: verify-cert

    // ANCHOR: receive-items
    /// Stores each line of a JSON Lines body as it arrives. A line that does not parse is an `Err`, and `?` refuses the
    /// request.
    async fn import_products(
        &self,
        mut params: ops::import_products::Params,
        _: ops::import_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::import_products::Result {
        use futures_util::StreamExt as _;
        let mut lines = 0;
        while let Some(line) = params.body.next().await {
            let line = line?;
            lock(&self.stock)?.insert(line.sku.into_inner(), line.jars.get());
            lines += 1;
        }
        Ok(ops::import_products::Response::Ok(types::Imported::new(lines)))
    }
    // ANCHOR_END: receive-items

    // ANCHOR: receive-form
    /// Every part is decoded before the handler runs: `params.body.title` is the text and `params.body.image` the
    /// bytes with their media type.
    async fn put_label(
        &self,
        params: ops::put_label::Params,
        _: ops::put_label::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::put_label::Result {
        let types::PutLabelBody { title, image } = params.body;
        lock(&self.labels)?.insert(params.sku.into_inner(), Label { title, media: image.content_type });
        Ok(ops::put_label::Response::NoContent)
    }
    // ANCHOR_END: receive-form

    async fn report_stock(
        &self,
        params: ops::report_stock::Params,
        _: ops::report_stock::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::report_stock::Result {
        lock(&self.stock)?.insert(params.body.sku.into_inner(), params.body.jars.get());
        Ok(ops::report_stock::Response::NoContent)
    }
}

/// The CLI of the staff. It owns the generated client.
struct Cli<T> {
    client: api::Client<T>,
}

impl<T: api::Transport> Cli<T> {
    // ANCHOR: device-flow
    /// Signs in on another device. The member of the staff opens a page and types the code. Meanwhile this polls until
    /// they did.
    async fn sign_in(&mut self) -> Result<(), api::ClientError> {
        let code = self.client.device_start_staff("shop-cli", &[ops::StaffScope::CatalogWrite]).await?;
        println!("Open {} and enter {}", code.verification_uri, code.user_code);
        let mut wait = Duration::from_secs(code.interval);
        loop {
            tokio::time::sleep(wait).await;
            match self.client.device_poll_staff("shop-cli", &code).await? {
                api::DevicePoll::Ready(_) => return Ok(()), // the token is now the credential of the client
                api::DevicePoll::Pending => {}
                api::DevicePoll::SlowDown => wait += Duration::from_secs(5),
            }
        }
    }
    // ANCHOR_END: device-flow

    // ANCHOR: send-items
    /// Imports the stock of two honeys as one JSON Lines body.
    async fn import(&self) -> Result<i32, Box<dyn std::error::Error + Send + Sync>> {
        let lines = vec![
            types::StockLine::builder().sku("ACA-0500").jars(120).build()?,
            types::StockLine::builder().sku("CHE-0250").jars(48).build()?,
        ];
        let params = ops::import_products::Params::new(api::Items::List(lines));
        Ok(self.client.import_products(params).await?.into_result()?.lines)
    }
    // ANCHOR_END: send-items

    // ANCHOR: send-form
    /// Sends a title and a label image as one `multipart/form-data` body. Each property of the schema is one part.
    /// The image goes out as `image/png`, the first type that the description lists for it.
    async fn label(&self, sku: &str, png: Vec<u8>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let body = types::PutLabelBody { title: Some("Acacia honey".to_owned()), image: api::Binary::from(png) };
        self.client.put_label(ops::put_label::Params::new(sku.try_into()?, body)).await?.into_result()?;
        Ok(())
    }
    // ANCHOR_END: send-form
}

/// A CLI whose requests reach `office` in memory. The token endpoints of the authorization server answer on the same
/// transport: the first poll is pending, the second has the token `write`.
fn cli(office: Arc<BackOffice>) -> Cli<impl api::Transport> {
    let service = api::Server::new(office).into_service();
    let polls = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let json = |status, body: serde_json::Value| {
        honig::__private::body_response(status, "application/json", body.to_string().into_bytes())
    };
    let transport = tower::service_fn(move |req: api::Request| {
        let answered = match req.uri().path() {
            "/oauth/device" => Err(json(
                200,
                serde_json::json!({"device_code": "d", "user_code": "WDJB-MJHT", "interval": 0,
                "verification_uri": "https://shop.example.com/device", "expires_in": 600}),
            )),
            "/oauth/token" if polls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 => {
                Err(json(400, serde_json::json!({"error": "authorization_pending"})))
            }
            "/oauth/token" => Err(json(200, serde_json::json!({"access_token": "write", "token_type": "Bearer"}))),
            _ => Ok(service.handle(req)),
        };
        async move {
            Ok::<_, std::convert::Infallible>(match answered {
                Ok(served) => served.await,
                Err(token) => token,
            })
        }
    });
    Cli { client: api::Client::new(transport) }
}

#[tokio::test]
async fn the_staff_signs_in_on_another_device_and_imports_the_stock() {
    let office = Arc::new(BackOffice::default());
    let mut cli = cli(Arc::clone(&office));
    assert!(cli.import().await.is_err(), "no token yet");
    cli.sign_in().await.unwrap();
    assert_eq!(cli.import().await.unwrap(), 2);
    let stock = office.stock.lock().unwrap().clone();
    assert_eq!(stock, BTreeMap::from([("ACA-0500".to_owned(), 120), ("CHE-0250".to_owned(), 48)]));
}

#[tokio::test]
async fn a_label_arrives_with_its_title_and_its_media_type() {
    let office = Arc::new(BackOffice::default());
    let mut cli = cli(Arc::clone(&office));
    cli.sign_in().await.unwrap();
    cli.label("ACA-0500", vec![0x89, b'P', b'N', b'G']).await.unwrap();
    let labels = office.labels.lock().unwrap().clone();
    let label = Label { title: Some("Acacia honey".to_owned()), media: Some("image/png".to_owned()) };
    assert_eq!(labels, BTreeMap::from([("ACA-0500".to_owned(), label)]));
    assert!(cli.label("acacia", vec![]).await.is_err(), "the SKU is checked before anything is sent");
}

fn report(headers: &[(&'static str, &'static str)], body: &'static str) -> u16 {
    let mut req = honig::__private::new_request("POST", "/stock".to_owned(), vec![]).unwrap();
    for (name, value) in headers {
        req.headers_mut().append(*name, honig::http::HeaderValue::from_static(value));
    }
    req.headers_mut().append("content-type", honig::http::HeaderValue::from_static("application/json"));
    *req.body_mut() = honig::Body::from(body.as_bytes().to_vec());
    honig::block_on(api::Server::new(BackOffice::default()).into_service().handle(req)).status().as_u16()
}

#[test]
fn only_a_verified_certificate_reports_the_stock() {
    let line = r#"{"sku": "ACA-0500", "jars": 7}"#;
    let verified = [("x-client-verify", "SUCCESS"), ("x-client-subject", "CN=warehouse")];
    assert_eq!(report(&verified, line), 204);
    assert_eq!(report(&[("x-client-subject", "CN=warehouse")], line), 401, "the terminator did not vouch for it");
    assert_eq!(report(&[("authorization", "Bearer write")], line), 401, "a token of the staff is no certificate");
    assert_eq!(report(&verified, r#"{"sku": "ACA-0500", "jars": -1}"#), 400);
}

#[test]
fn a_token_without_the_scope_cannot_import() {
    let mut req = honig::__private::new_request("POST", "/products/import".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", honig::http::HeaderValue::from_static("Bearer read"));
    req.headers_mut().append("content-type", honig::http::HeaderValue::from_static("application/jsonl"));
    let refused = honig::block_on(api::Server::new(BackOffice::default()).into_service().handle(req));
    assert_eq!(refused.status(), 403);
}
