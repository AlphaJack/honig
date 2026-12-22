//! Hand-written checks for the `edge` fixture.

use crate::support;

use assert_matches::assert_matches;
use honig::__private::{json_decode, new_request};
use honig::Body;
use honig::http::HeaderValue;
use honig::http::header;
use std::sync::Arc;
use std::sync::Mutex;

use e2e::v30_edge::api::{self, operations as ops, types};
use honig::http::StatusCode;
use serde_json::json;

#[test]
fn link_request_body_is_typed_after_the_target() {
    let body = serde_json::json!({
        "status": "confirmed",
        "total": {"amountCents": 9_007_199_254_740_993_i64, "currency": "EUR"},
        "vehicle": {"kind": "van", "cargoLitres": 900}
    });
    let response: types::Order = serde_json::from_value(serde_json::json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "createdAt": "2024-01-01T00:00:00Z",
        "status": body["status"],
        "total": body["total"],
        "vehicle": body["vehicle"]
    }))
    .unwrap();
    let again = ops::get_order::links::reorder(&response).expect("the response body becomes the new request body");
    // The target's request body type: `readOnly` `id` and `createdAt` are not part of it.
    let order: types::OrderRequest = again.body;
    assert_eq!(order.total.amount_cents, 9_007_199_254_740_993, "int64 beyond 2^53 survives");
    // `oneOf` accepts exactly one branch: `Vehicle` is checked, and `as_ref` returns its variants.
    assert_matches!(order.vehicle.as_ref(), types::VehicleVariants::Van(_));
}

#[test]
fn open_objects_keep_unknown_keys() {
    let json = json!({"name": "Ann", "email": null, "vip": true, "tier": {"level": 3}});
    let customer: types::Customer = serde_json::from_value(json).expect("decodes");
    assert_eq!(customer.additional_properties.get("vip"), Some(&serde_json::json!(true)));
    let back = serde_json::to_value(&customer).expect("encodes");
    assert_eq!(back["tier"]["level"], 3, "a proxy roundtrip keeps what it does not know");
}

/// An extra entry built by hand with a declared name goes out once, at the declared field's value. The object then
/// decodes again: its decoder refuses a name written twice.
#[test]
fn an_extra_entry_named_like_a_field_is_written_once() {
    let mut customer = types::builders::Customer { name: "Ann" }.build().expect("a valid name");
    customer.additional_properties.insert("name".to_owned(), json!("Bob"));
    customer.additional_properties.insert("vip".to_owned(), json!(true));
    let text = serde_json::to_string(&customer).expect("encodes");
    assert_eq!(text, r#"{"name":"Ann","vip":true}"#);
    let back: types::Customer = serde_json::from_str(&text).expect("decodes");
    assert_eq!(back.name, "Ann");
}

#[test]
fn spec_defaults_fill_absent_values() {
    let p: types::Problem = serde_json::from_value(json!({"title":"Nope","status":404})).expect("decodes");
    assert_eq!(p.type_, "about:blank");
    assert_eq!(ops::list_orders::Params::default().limit, 20);
}

/// The one credential of each scheme.
const TOKEN: &str = "t";

/// Records the `limit` of the last list of orders and each document that a client uploads.
#[derive(Default)]
struct Seen {
    limit: Mutex<Option<i32>>,
    documents: Mutex<Vec<String>>,
}

impl api::Api for Seen {
    type Bearer = ();
    type ApiKey = ();
    type Tenant = ();

    async fn verify_bearer(&self, token: &str, _: &api::Request) -> Result<Option<()>, api::ApiError> {
        Ok((token == TOKEN).then_some(()))
    }
    async fn verify_api_key(&self, key: &str, _: &api::Request) -> Result<Option<()>, api::ApiError> {
        Ok((key == TOKEN).then_some(()))
    }
    async fn verify_tenant(&self, tenant: &str, _: &api::Request) -> Result<Option<()>, api::ApiError> {
        Ok((tenant == TOKEN).then_some(()))
    }

    async fn list_orders(
        &self,
        req: ops::list_orders::Request<Self>,
    ) -> Result<ops::list_orders::Response, api::ApiError> {
        if let Ok(mut s) = self.limit.lock() {
            *s = Some(req.params.limit.get());
        }
        Err(api::ApiError::new(StatusCode::IM_A_TEAPOT, &types::Problem::new("seen", StatusCode::IM_A_TEAPOT.as_u16())))
    }
    async fn create_order(
        &self,
        req: ops::create_order::Request<Self>,
    ) -> Result<ops::create_order::Response, api::ApiError> {
        let sent = req.params.body;
        let order = types::builders::Order { status: sent.status, total: sent.total, vehicle: sent.vehicle }.build()?;
        Ok(ops::create_order::Response::Created(Box::new(order)))
    }
    async fn get_order(&self, req: ops::get_order::Request<Self>) -> Result<ops::get_order::Response, api::ApiError> {
        let missing = format!("no order {}", req.params.order_id);
        Ok(ops::get_order::Response::NotFound(types::Problem::new(missing, StatusCode::NOT_FOUND.as_u16())))
    }
    async fn upload_document(
        &self,
        req: ops::upload_document::Request<Self>,
    ) -> Result<ops::upload_document::Response, api::ApiError> {
        let document = format!("{:?} of {}", req.params.body.kind, req.params.order_id);
        self.documents.lock().unwrap().push(document);
        Ok(ops::upload_document::Response::NoContent)
    }
    async fn cookie_form_fa(
        &self,
        req: ops::cookie_form_fa::Request,
    ) -> Result<ops::cookie_form_fa::Response, api::ApiError> {
        COOKIE.with(|c| *c.borrow_mut() = Some(format!("{:?}", req.params.color)));
        Ok(ops::cookie_form_fa::Response::NoContent)
    }
    async fn cookie_form_fo(
        &self,
        req: ops::cookie_form_fo::Request,
    ) -> Result<ops::cookie_form_fo::Response, api::ApiError> {
        COOKIE.with(|c| *c.borrow_mut() = Some(format!("{:?}", req.params.color)));
        Ok(ops::cookie_form_fo::Response::NoContent)
    }
}

thread_local! {
    /// The `color` cookie that the server decoded last, as `Debug` text.
    static COOKIE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// A client whose `Cookie` header goes to the returned slot. Its server records what it decoded in `COOKIE`.
fn cookie_client() -> (api::Client, Arc<Mutex<Option<String>>>) {
    let sent = Arc::new(Mutex::new(None::<String>));
    let log = Arc::clone(&sent);
    let service = api::Server::new(Seen::default()).into_service();
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            *log.lock().unwrap() = req.headers().get("cookie").and_then(|v| v.to_str().ok()).map(String::from);
            service.handle(req)
        }),
    )
    .unwrap();
    (client, sent)
}

/// 3.0 allows `explode: false` on a cookie: items are joined with commas as in the query.
#[tokio::test]
async fn a_cookie_with_explode_false_joins_its_items_with_commas() {
    let (client, sent) = cookie_client();
    let colors = ["blue", "black", "brown"].map(String::from).to_vec();
    let want = format!("{colors:?}");
    client.cookie_form_fa(ops::cookie_form_fa::builders::Params { color: colors }).await.expect("204");
    assert_eq!(sent.lock().unwrap().take().as_deref(), Some("color=blue,black,brown"));
    assert_eq!(COOKIE.with(|c| c.borrow_mut().take()), Some(want), "the server decodes what the client wrote");

    let rgb: types::CookieFormFoColor = serde_json::from_value(json!({"R": 100, "G": 200, "B": 150})).expect("R, G, B");
    let want = format!("{rgb:?}");
    client.cookie_form_fo(ops::cookie_form_fo::builders::Params { color: rgb }).await.expect("204");
    assert_eq!(sent.lock().unwrap().take().as_deref(), Some("color=R,100,G,200,B,150"));
    assert_eq!(COOKIE.with(|c| c.borrow_mut().take()), Some(want), "the server decodes what the client wrote");
}

#[tokio::test]
async fn the_server_applies_parameter_defaults() {
    let seen = Arc::new(Seen::default());
    let mut req = new_request("GET", "/orders".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::try_from("Bearer t".to_owned()).unwrap());
    api::Server::new(Arc::clone(&seen)).into_service().handle(req).await;
    assert_eq!(*seen.limit.lock().unwrap(), Some(20));
}

#[tokio::test]
async fn the_client_leaves_out_a_parameter_at_its_default() {
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&sent);
    let service = api::Server::new(Seen::default()).into_service();
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            log.lock().unwrap().push(req.uri().to_string());
            service.handle(req)
        }),
    )
    .unwrap()
    .with_bearer("t");
    for limit in [20, 5] {
        let params =
            ops::list_orders::Params::new().limit(types::ListOrdersLimit::try_from(limit).expect("a valid limit"));
        drop(client.list_orders(params).await);
    }
    // An enum default too.
    let params = ops::list_orders::Params::new().sort(types::ListOrdersSort::Oldest);
    drop(client.list_orders(params).await);
    // `limit: 20` and `sort: newest` are the defaults: the same as leaving them out, which some servers require.
    assert_eq!(*sent.lock().unwrap(), ["/orders", "/orders?limit=5", "/orders?sort=oldest"]);
}

/// The status of the answer to an order with `body`.
async fn create_order(body: &serde_json::Value) -> u16 {
    let mut req = new_request("POST", "/orders".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::try_from("Bearer t".to_owned()).unwrap());
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    *req.body_mut() = Body::from(serde_json::to_vec(body).unwrap());
    api::Server::new(Seen::default()).into_service().handle(req).await.status().as_u16()
}

/// The created order is the one that the request sent, a missing order names its ID, and an upload is kept with its
/// order.
#[tokio::test]
async fn each_order_operation_answers_from_its_request() {
    let seen = Arc::new(Seen::default());
    let client = api::Client::new("", api::Server::new(Arc::clone(&seen)).into_service()).unwrap().with_bearer(TOKEN);
    let sent: types::OrderRequest = serde_json::from_value(
        json!({"status":"draft","total":{"amountCents":250,"currency":"EUR"},"vehicle":{"kind":"car","seats":2}}),
    )
    .unwrap();
    let created = client.create_order(sent).await.unwrap();
    assert_matches!(created, ops::create_order::Response::Created(order) if order.total.amount_cents == 250);
    let id = "00000000-0000-0000-0000-000000000001";
    let missing = client.get_order(ops::get_order::builders::Params { order_id: id }.build().unwrap()).await.unwrap();
    assert_matches!(missing, ops::get_order::Response::NotFound(p) if p.title == format!("no order {id}"));
    let document = types::UploadDocumentBody::new(vec![1, 2], types::UploadDocumentBodyKind::Invoice);
    let upload = ops::upload_document::builders::Params { order_id: id, body: document }.build().unwrap();
    client.upload_document(upload).await.unwrap();
    assert_eq!(*seen.documents.lock().unwrap(), [format!("Invoice of {id}")]);
}

#[tokio::test]
async fn a_number_with_a_zero_fraction_is_an_integer() {
    let order = async |cents: serde_json::Value| {
        create_order(
            &json!({"status":"draft","total":{"amountCents":cents,"currency":"EUR"},"vehicle":{"kind":"car","seats":2}}),
        ).await
    };
    // JSON Schema 2020-12: 1.0 is an integer. 201: the handler ran.
    assert_eq!(order(json!(1.0)).await, 201);
    assert_eq!(order(json!(1.5)).await, 400);
}

#[tokio::test]
async fn a_branch_that_takes_any_value_lets_any_value_through() {
    let order = json!({"status":"draft","total":{"amountCents":1,"currency":"EUR"},"vehicle":{"kind":"car","seats":2}});
    for discount in [json!(null), json!({"amountCents": 5, "currency": "EUR"}), json!("SUMMER")] {
        let mut body = order.clone();
        body["discount"] = discount.clone();
        // 201: the handler ran. 400 would be a violation.
        assert_eq!(create_order(&body).await, 201, "discount {discount}");
    }
}

/// `Other` stores what the client sent. A member that no `serde_json::Value` can store is an error, never `null`.
#[test]
fn a_member_that_other_cannot_store_is_refused() {
    let decode = |body: &[u8]| json_decode::<types::OrderDiscount, _>(None, body);
    assert_matches!(decode(br#"{"code": "SPRING"}"#), Ok(types::OrderDiscount::Other(v)) if v == json!({"code": "SPRING"}));
    for body in [
        b"{\"code\": \"SPR\xffNG\"}".as_slice(),
        br#"{"code": "\uqqqq"}"#,
        br#"{"code": "\ud800"}"#,
        br#"{"code": 1e999}"#,
    ] {
        assert_matches!(decode(body), Err(_), "{}", body.escape_ascii());
    }
}

#[tokio::test]
async fn rejections_use_the_described_error_schema() {
    let mut req = new_request("POST", "/orders".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::try_from("Bearer t".to_owned()).unwrap());
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    *req.body_mut() = Body::from(
        serde_json::to_vec(
            &json!({"status":"bogus","total":{"amountCents":1,"currency":"EUR"},"vehicle":{"kind":"car","seats":2}}),
        )
        .unwrap(),
    );
    let r = api::Server::new(Seen::default()).into_service().handle(req).await;
    assert_eq!(
        (r.status().as_u16(), r.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or(""))),
        (400, "application/problem+json")
    );
    // The spec's own `Problem` type decodes it: a third-party client would too.
    let p: types::Problem = serde_json::from_slice(r.body().bytes()).expect("a Problem");
    assert_eq!((p.status, p.title.as_str()), (400, "Bad Request"));
    let v: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
    assert_eq!(v["errors"][0]["pointer"], "#/status", "{v}");
}

/// `new` accepts any value that converts into an argument without loss: an `i32` into an `i64` field.
#[test]
fn new_widens_an_integer() {
    let seats: i32 = 5;
    assert_eq!(types::Car::new("van", seats).seats, 5_i64);
}

/// An OAS 3.0 pattern is read as ECMA-262 5.1: `\000-\037` is the control characters.
#[test]
fn a_pattern_without_unicode_mode_refuses_a_control_character() {
    assert!(serde_json::from_value::<types::Note>(json!("Leave at the door")).is_ok());
    assert!(serde_json::from_value::<types::Note>(json!("Leave\tat the door")).is_err());
}

/// `nullable: true` with `enum: [null]` takes `null` alone, so a `oneOf` beside an object branch takes both values.
#[test]
fn an_enum_of_null_alone_takes_only_null() {
    let money = json!({"credit": {"amountCents": 500, "currency": "EUR"}});
    for value in [money, json!({"credit": null})] {
        assert!(serde_json::from_value::<types::Invoice>(value.clone()).is_ok(), "{value}");
    }
    assert!(serde_json::from_value::<types::Invoice>(json!({"credit": {}})).is_err());
}
