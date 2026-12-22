//! Hand-written checks for the `validation` fixture. They run against the module that `tests/regen.rs` keeps fresh.

use assert_matches::assert_matches;
use honig::__private::new_request;
use honig::Body;
use honig::Rejection;
use honig::http::HeaderValue;
use honig::http::header;
use std::sync::{Arc, Mutex};

use e2e::v32_validation::api::{self, operations as ops, types};
use honig::http::StatusCode;
use serde_json::json;

use crate::wide_events;

/// The customer server. It keeps each body that it accepts.
#[derive(Default)]
struct Customers {
    imported: Mutex<Vec<ops::add_customer::Body>>,
    shipments: Mutex<Vec<types::Shipment>>,
    addresses: Mutex<Vec<types::AddAddressBody>>,
    badges: Mutex<Vec<Option<ops::add_badge::Body>>>,
    closed: Mutex<Vec<ops::add_closed::Body>>,
    orders: Mutex<Vec<types::Order>>,
    documents: Mutex<Vec<types::Document>>,
    returns: Mutex<Vec<types::Return>>,
    claims: Mutex<Vec<types::Claim>>,
}

async fn shipment(body: &serde_json::Value) -> api::Response {
    post("/shipments", "application/json", serde_json::to_vec(body).unwrap()).await
}

/// Each entry of the RFC 9457 `errors` member of a 400 response: its `pointer` and `detail`.
fn violations(r: &api::Response) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap_or_default();
    v["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| format!("{} {}", x["pointer"].as_str().unwrap_or(""), x["detail"].as_str().unwrap_or("")))
        .collect()
}

#[tokio::test]
async fn untyped_keywords_pass_when_satisfied() {
    let ok = shipment(
        &json!({"kind":"domestic","parcels":[{"fragile":true},{"fragile":false}],"labels":{"xa":"ab","team":"core"}}),
    )
    .await;
    assert_eq!(ok.status().as_u16(), 201, "{:?}", violations(&ok));
}

/// Each keyword is reported on its own: a request is refused at its first violation.
#[tokio::test]
async fn untyped_keywords_report_each_failure() {
    let ok = || json!({"kind":"domestic","parcels":[{"fragile":true}]});
    let with = |key: &str, value: serde_json::Value| {
        let mut body = ok();
        body[key] = value;
        body
    };
    for (body, expected) in [
        (with("insured", json!(true)), "`insurer` is required when `insured` is present"), // dependentRequired
        (with("parcels", json!([{"fragile": false}])), "must contain at least 1 matching item(s), found 0"), // contains
        (with("labels", json!({"Upper": "x"})), "does not match `^[a-z]+$`"),              // propertyNames
        (with("labels", json!({"xlong": "abcd"})), "at most 3 characters allowed, found 4"), // patternProperties
    ] {
        let r = shipment(&body).await;
        assert_eq!(r.status().as_u16(), 400, "{body}");
        let v = violations(&r).join("\n");
        assert!(v.contains(expected), "missing `{expected}` in:\n{v}");
    }
}

/// Each violation names the keyword that the value breaks, also when the check runs inside decoding.
#[tokio::test]
async fn each_violation_names_its_keyword() {
    let customer = |key: &str, value: serde_json::Value| {
        let mut body = json!({"name": "Ana", "tier": "gold"});
        body[key] = value;
        body
    };
    let shipment_with = |key: &str, value: serde_json::Value| {
        let mut body = json!({"kind": "domestic", "parcels": [{"fragile": true}]});
        body[key] = value;
        body
    };
    let customers = [
        (customer("name", json!("A")), "minLength"),
        (customer("name", json!("Annabella Smith")), "maxLength"),
        (customer("name", json!("ana")), "pattern"),
        (customer("name", json!(7)), "type"),
        (customer("age", json!(-1)), "minimum"),
        (customer("age", json!(150)), "exclusiveMaximum"),
        (customer("score", json!(0.3)), "multipleOf"),
        (customer("tags", json!([])), "minItems"),
        (customer("tags", json!(["a", "a"])), "uniqueItems"),
        (customer("tier", json!("silver")), "enum"),
        (customer("email", json!("not mail")), "format"),
        (customer("meta", json!({"a": "1", "b": "2", "c": "3"})), "maxProperties"),
        (customer("loyalty", json!(true)), "oneOf"),
        (json!({"name": "Ana"}), "required"),
    ];
    for (body, keyword) in customers {
        let r = post("/customers", "application/json", serde_json::to_vec(&body).unwrap()).await;
        assert_eq!(
            r.headers().get("x-keyword").map(HeaderValue::as_bytes),
            Some(keyword.as_bytes()),
            "{body}: {:?}",
            violations(&r)
        );
    }
    let shipments = [
        (shipment_with("insured", json!(true)), "dependentRequired"),
        (shipment_with("parcels", json!([{"fragile": false}])), "minContains"),
        (shipment_with("parcels", json!([{"fragile": true}, {"fragile": true}, {"fragile": true}])), "maxContains"),
        (json!({"kind": "domestic", "customs": "none", "insurer": "acme", "parcels": [{"fragile": true}]}), "not"),
        (shipment_with("labels", json!({"Upper": "x"})), "pattern"),
        (shipment_with("scores", json!({"A1": 1})), "additionalProperties"),
    ];
    for (body, keyword) in shipments {
        let r = shipment(&body).await;
        assert_eq!(
            r.headers().get("x-keyword").map(HeaderValue::as_bytes),
            Some(keyword.as_bytes()),
            "{body}: {:?}",
            violations(&r)
        );
    }
}

/// A body that is no JSON text reaches `error_response` as `Decode`, which breaks no keyword. JSON of the wrong shape
/// is `Invalid`.
#[tokio::test]
async fn a_body_that_is_not_json_breaks_no_keyword() {
    for (body, keyword) in [
        (b"{".as_slice(), None),
        (br#"{"name": "Ana", "tier": "gold""#.as_slice(), None),
        (b"{\"name\": \"\xff\", \"tier\": \"gold\"}".as_slice(), None),
        (br#"{"name": 5, "tier": "gold"}"#.as_slice(), Some(b"type".as_slice())),
    ] {
        let r = post("/customers", "application/json", body.to_vec()).await;
        let sent = String::from_utf8_lossy(body);
        assert_eq!(r.status().as_u16(), 400, "{sent}");
        assert_eq!(r.headers().get("x-keyword").map(HeaderValue::as_bytes), keyword, "{sent}");
    }
}

/// `if kind == international then required: [customs]` is typed. `customs` is a
/// `String` in the `International` variant. So a body without it does not decode.
#[tokio::test]
async fn if_then_requirement_is_a_decode_error() {
    let r = shipment(&json!({"kind": "international", "parcels": [{"fragile": true}]})).await;
    assert_eq!(r.status().as_u16(), 400);
    assert!(
        String::from_utf8_lossy(r.body().bytes()).contains("customs"),
        "{}",
        String::from_utf8_lossy(r.body().bytes())
    );
}

/// A request is refused at its first violation: each value here breaks one keyword.
#[tokio::test]
async fn not_and_max_contains_reject() {
    let r = shipment(&json!({"kind":"domestic","customs":"none","insurer":"acme","parcels":[{"fragile":true}]})).await;
    let v = violations(&r).join("\n");
    assert!(v.contains("# matches `not`"), "{v}");
    let r = shipment(&json!({"kind":"domestic","parcels":[{"fragile":true},{"fragile":true},{"fragile":true}]})).await;
    let v = violations(&r).join("\n");
    assert!(v.contains("contains 3 matching items, more than allowed"), "{v}");
}

/// The `Refusal` that `createShipment` declares, with the `errors` of the problem: the schema accepts other members.
#[derive(serde::Serialize)]
struct ShipmentRefusal {
    #[serde(flatten)]
    refusal: types::Refusal,
    errors: Vec<honig::ProblemError>,
}

impl api::Api for Customers {
    /// Answers in the `Refusal` that `createShipment` declares, else with the problem of the rejection. Names the
    /// keyword that the value broke in `x-keyword`.
    fn error_response(rejected: api::RejectedRequest) -> api::Response {
        let keyword = if let Rejection::Invalid(v) = &rejected.rejection { Some(v.keyword.as_str()) } else { None };
        let mut r = if rejected.operation == Some(ops::Operation::CreateShipment) {
            let refusal = types::Refusal::new(rejected.message());
            rejected.json(&ShipmentRefusal { refusal, errors: rejected.problem().errors })
        } else {
            rejected.response()
        };
        if let Some(keyword) = keyword {
            r.headers_mut().insert("x-keyword", HeaderValue::from_static(keyword));
        }
        r
    }

    async fn login(&self, req: ops::login::Request) -> Result<ops::login::Response, api::ApiError> {
        // The request type has the password and no token; the response type the reverse.
        let types::LoginRequest { user, password: _ } = req.params.body;
        let reply = types::builders::Login { user, token: "t0k" }.build();
        Ok(ops::login::Response::Created(reply))
    }
    async fn get_mode(&self, req: ops::get_mode::Request) -> Result<ops::get_mode::Response, api::ApiError> {
        let open = OPENING_HOURS.contains(&req.params.hour.get());
        Ok(ops::get_mode::Response::Ok(if open { types::GetModeOk::On } else { types::GetModeOk::Off }))
    }
    async fn create_shipment(
        &self,
        req: ops::create_shipment::Request,
    ) -> Result<ops::create_shipment::Response, api::ApiError> {
        self.shipments.lock().unwrap().push(req.params.body);
        Ok(ops::create_shipment::Response::Created)
    }
    async fn create_customer(
        &self,
        req: ops::create_customer::Request,
    ) -> Result<ops::create_customer::Response, api::ApiError> {
        tracing::info!(tenant = "acme");
        if req.params.body.name.as_str() == "Taken" {
            let body = types::Problem::new(types::ProblemCode::Taken, 409, "the name is taken");
            Err(api::ApiError::new(StatusCode::CONFLICT, &body))
        } else {
            Ok(ops::create_customer::Response::Created(Box::new(req.params.body)))
        }
    }
    async fn add_customer(
        &self,
        req: ops::add_customer::Request,
    ) -> Result<ops::add_customer::Response, api::ApiError> {
        if let Ok(mut imported) = self.imported.lock() {
            imported.push(req.params.body);
        }
        Ok(ops::add_customer::Response::Created)
    }
    async fn add_address(&self, req: ops::add_address::Request) -> Result<ops::add_address::Response, api::ApiError> {
        self.addresses.lock().unwrap().push(req.params.body);
        Ok(ops::add_address::Response::Created)
    }
    async fn add_badge(&self, req: ops::add_badge::Request) -> Result<ops::add_badge::Response, api::ApiError> {
        self.badges.lock().unwrap().push(req.params.body);
        Ok(ops::add_badge::Response::Created)
    }
    async fn add_closed(&self, req: ops::add_closed::Request) -> Result<ops::add_closed::Response, api::ApiError> {
        self.closed.lock().unwrap().push(req.params.body);
        Ok(ops::add_closed::Response::Created)
    }
    async fn place_order(&self, req: ops::place_order::Request) -> Result<ops::place_order::Response, api::ApiError> {
        self.orders.lock().unwrap().push(req.params.body);
        Ok(ops::place_order::Response::Created)
    }
    async fn submit_document(
        &self,
        req: ops::submit_document::Request,
    ) -> Result<ops::submit_document::Response, api::ApiError> {
        self.documents.lock().unwrap().push(req.params.body);
        Ok(ops::submit_document::Response::Created)
    }
    async fn submit_return(
        &self,
        req: ops::submit_return::Request,
    ) -> Result<ops::submit_return::Response, api::ApiError> {
        self.returns.lock().unwrap().push(req.params.body);
        Ok(ops::submit_return::Response::Created)
    }
    async fn submit_claim(
        &self,
        req: ops::submit_claim::Request,
    ) -> Result<ops::submit_claim::Response, api::ApiError> {
        self.claims.lock().unwrap().push(req.params.body);
        Ok(ops::submit_claim::Response::Created)
    }
    async fn get_return(&self, req: ops::get_return::Request) -> Result<ops::get_return::Response, api::ApiError> {
        let record =
            types::builders::ReturnRecord {}.uid(1).title("Panel").price(19.5).tags(vec!["gift".to_owned()]).build();
        Ok(ops::get_return::Response::Ok(types::Refunded::new(req.params.id, vec![record]).into()))
    }
}

async fn post(path: &str, media: &str, body: Vec<u8>) -> api::Response {
    post_to(&Arc::default(), path, media, body).await
}

/// Sends a request to a server of `customers`, which keeps what it accepts.
async fn post_to(customers: &Arc<Customers>, path: &str, media: &str, body: Vec<u8>) -> api::Response {
    let mut req = new_request("POST", path.to_owned(), vec![]).unwrap();
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::try_from(media.to_owned()).unwrap());
    *req.body_mut() = Body::from(body);
    api::Server::new(Arc::clone(customers)).into_service().handle(req).await
}

/// An address form and an order reach their handlers whole.
#[tokio::test]
async fn an_address_and_an_order_are_kept_as_sent() {
    let customers = Arc::default();
    let form = b"name=Alice&tags=gift,fragile&address%5Bstreet%5D=1+Market+Square&address%5Bpostcode%5D=10115";
    let r = post_to(&customers, "/customers/addresses", "application/x-www-form-urlencoded", form.to_vec()).await;
    assert_eq!(r.status().as_u16(), 201, "{}", String::from_utf8_lossy(r.body().bytes()));
    let addresses = customers.addresses.lock().unwrap().clone();
    let kept: Vec<_> = addresses.iter().map(|a| (a.name.as_str(), a.address.postcode.as_str())).collect();
    assert_eq!(kept, [("Alice", "10115")]);
    let order = json!({
        "buyer": {"name": "Anne", "address": {"street": "1 Market Square", "postcode": "10115"}},
        "lines": [{"sku": "SKU-0001", "quantity": 2, "price": {"cents": 1900, "currency": "EUR"}}]
    });
    let r = post_to(&customers, "/orders", "application/json", serde_json::to_vec(&order).unwrap()).await;
    assert_eq!(r.status().as_u16(), 201, "{}", String::from_utf8_lossy(r.body().bytes()));
    let orders = customers.orders.lock().unwrap().clone();
    assert_eq!(orders.iter().map(|o| serde_json::to_value(o).unwrap()).collect::<Vec<_>>(), [order]);
}

/// The hours in which the shop is in its `on` mode.
const OPENING_HOURS: std::ops::Range<i64> = 8..20;

/// The mode follows the hour that the request asks about.
#[tokio::test]
async fn the_mode_follows_the_hour_asked() {
    let client = api::Client::new("", api::Server::new(Customers::default()).into_service()).unwrap();
    let at = async |hour: i64| client.get_mode(ops::get_mode::builders::Params { hour }.build().unwrap()).await;
    assert_eq!(at(9).await.unwrap(), ops::get_mode::Response::Ok(types::GetModeOk::On));
    assert_eq!(at(22).await.unwrap(), ops::get_mode::Response::Ok(types::GetModeOk::Off));
}

/// A body declared with several media types is checked whichever one arrives.
#[tokio::test]
async fn every_media_type_of_a_body_is_validated() {
    let ok = post(
        "/customers/import",
        "application/json",
        serde_json::to_vec(&json!({"name":"Ann","tier":"gold"})).unwrap(),
    )
    .await;
    assert_eq!(ok.status().as_u16(), 201, "{}", String::from_utf8_lossy(ok.body().bytes()));
    let json = post(
        "/customers/import",
        "application/json",
        serde_json::to_vec(&json!({"name":"Ann","tier":"gold","age":150})).unwrap(),
    )
    .await;
    assert_eq!(json.status().as_u16(), 400, "{}", String::from_utf8_lossy(json.body().bytes()));
    assert!(violations(&json).join("\n").contains("#/age"), "{:?}", violations(&json));
    let form =
        post("/customers/import", "application/x-www-form-urlencoded", b"name=Ann&tier=gold&age=150".to_vec()).await;
    assert_eq!(form.status().as_u16(), 400, "{}", String::from_utf8_lossy(form.body().bytes()));
    assert!(violations(&form).join("\n").contains("#/age"), "{:?}", violations(&form));
}

/// The generated client sends a customer as a form and the generated server decodes the same customer.
#[tokio::test]
async fn a_customer_sent_as_a_form_arrives_whole() {
    let customers = Arc::new(Customers::default());
    let client = api::Client::new("", api::Server::new(Arc::clone(&customers)).into_service()).unwrap();
    let customer = types::builders::Customer { name: "Ann", tier: types::CustomerTier::Gold }.age(30).build().unwrap();
    let form = ops::add_customer::Body::XWwwFormUrlencoded(customer);
    let created = client.add_customer(ops::add_customer::Params::new(form.clone())).await.unwrap();
    assert_eq!(created, ops::add_customer::Response::Created);
    assert_eq!(*customers.imported.lock().unwrap(), [form]);
}

/// Untyped keywords of a several-media-types body are checked too. The
/// request leaves out the required `readOnly` id.
#[tokio::test]
async fn untyped_keywords_of_a_body_enum_are_checked_without_read_only_fields() {
    let body = |v: serde_json::Value| serde_json::to_vec(&v).unwrap();
    let customers = Arc::default();
    let badge = json!({"label":"gold","holders":["owner","ann"]});
    let ok = post_to(&customers, "/badges", "application/json", body(badge.clone())).await;
    assert_eq!(ok.status().as_u16(), 201, "{:?}", violations(&ok));
    let kept = customers.badges.lock().unwrap().clone();
    let Some(ops::add_badge::Body::Json(kept)) = kept.first().cloned().flatten() else { panic!("{kept:?}") };
    assert_eq!(serde_json::to_value(kept).unwrap(), badge);
    let refused = post("/badges", "application/json", body(json!({"label":"gold","holders":["ann"]}))).await;
    assert_eq!(refused.status().as_u16(), 400, "{}", String::from_utf8_lossy(refused.body().bytes()));
    let v = violations(&refused).join("\n");
    assert!(v.contains("#/holders must contain at least 1"), "{v}");
    assert!(!v.contains("#/id"), "a request has no readOnly id: {v}");
}

/// A union whose branches differ by JSON kind takes an object or an array as it is, escapes included, and refuses any
/// other kind with `oneOf`.
#[tokio::test]
async fn a_document_is_an_object_or_an_array() {
    let customers = Arc::new(Customers::default());
    let service = api::Server::new(Arc::clone(&customers)).into_service();
    let send = |body: &'static str| {
        let mut req = new_request("POST", "/documents".to_owned(), vec![]).unwrap();
        req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        *req.body_mut() = Body::from(body.as_bytes().to_vec());
        service.handle(req)
    };
    assert_eq!(send(r#"{"title":"Panel \"Nova\"","sizes":[1,2.5]}"#).await.status().as_u16(), 201);
    assert_eq!(send(r#"[{"sku":"A-1"},"gift"]"#).await.status().as_u16(), 201);
    let refused = send(r#""a title""#).await;
    assert_eq!(refused.status().as_u16(), 400, "{}", String::from_utf8_lossy(refused.body().bytes()));
    assert_eq!(violations(&refused), ["# matches no variant"]);
    let documents = customers.documents.lock().unwrap();
    assert_matches!(&documents[..], [types::Document::Object(title), types::Document::Array(items)] => {
        assert_eq!(title["title"], "Panel \"Nova\"");
        assert_eq!(title["sizes"], json!([1, 2.5]));
        assert_eq!(items[0]["sku"], "A-1");
    });
}

/// A union of two objects decodes the branch whose required members are there, escapes included. A value that no
/// branch decodes is refused with where and why the branch that fits fails.
#[tokio::test]
async fn a_return_is_a_refund_or_an_exchange() {
    let customers = Arc::new(Customers::default());
    let service = api::Server::new(Arc::clone(&customers)).into_service();
    let send = |body: &'static str| {
        let mut req = new_request("POST", "/returns".to_owned(), vec![]).unwrap();
        req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        *req.body_mut() = Body::from(body.as_bytes().to_vec());
        service.handle(req)
    };
    assert_eq!(send(r#"{"refund":4,"records":[{"title":"Panel \"Nova\""}]}"#).await.status().as_u16(), 201);
    assert_eq!(send(r#"{"exchange":5,"records":[]}"#).await.status().as_u16(), 201);
    let refused = send(r#"{"refund":4.5,"records":[{"title":"Panel \"Nova\""}]}"#).await;
    assert_eq!(refused.status().as_u16(), 400, "{}", String::from_utf8_lossy(refused.body().bytes()));
    assert_eq!(violations(&refused), ["#/refund invalid type: expected i64"]);
    // Both branches have the same records: one that does not decode is refused for itself, whatever the branch.
    for body in [r#"{"refund":4,"records":[{"uid":"7"}]}"#, r#"{"records":[{"uid":"7"}]}"#] {
        assert_eq!(violations(&send(body).await), ["#/records/0/uid invalid type: expected i64"], "{body}");
    }
    let refused = send(r#"{"refund":4,"exchange":5,"records":[]}"#).await;
    assert_eq!(violations(&refused), ["# matches 2 of `oneOf`, not exactly one"]);
    let returns = customers.returns.lock().unwrap();
    assert_matches!(&returns[..], [types::Return::Refund(refund), types::Return::Exchange(exchange)] => {
        assert_eq!((refund.refund, refund.records[0].title.as_deref()), (4, Some("Panel \"Nova\"")));
        assert_eq!(exchange.exchange, 5);
    });
}

/// A discriminated union decodes the branch that `kind` picks, wherever `kind` sits and escapes included. A branch that
/// does not decode is refused with where and why.
#[tokio::test]
async fn a_claim_is_picked_by_its_kind() {
    let customers = Arc::new(Customers::default());
    let service = api::Server::new(Arc::clone(&customers)).into_service();
    let send = |body: &'static str| {
        let mut req = new_request("POST", "/claims".to_owned(), vec![]).unwrap();
        req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        *req.body_mut() = Body::from(body.as_bytes().to_vec());
        service.handle(req)
    };
    assert_eq!(send(r#"{"kind":"refund","records":[{"title":"Panel \"Nova\""}]}"#).await.status().as_u16(), 201);
    assert_eq!(send(r#"{"records":[],"size":"L","kind":"exchange"}"#).await.status().as_u16(), 201);
    let refused = send(r#"{"kind":"exchange","records":[{"uid":"7"}]}"#).await;
    assert_eq!(refused.status().as_u16(), 400, "{}", String::from_utf8_lossy(refused.body().bytes()));
    assert_eq!(violations(&refused), ["#/records/0/uid invalid type: expected i64"]);
    let claims = customers.claims.lock().unwrap();
    assert_matches!(&claims[..], [types::Claim::RefundClaim(refund), types::Claim::ExchangeClaim(exchange)] => {
        assert_eq!(refund.records[0].title.as_deref(), Some("Panel \"Nova\""));
        assert_eq!(exchange.size, "L");
    });
}

/// A branch whose struct does not declare its tag is written with the tag after its fields, and decodes back.
#[tokio::test]
async fn a_return_without_its_tag_gets_it_written() {
    let service = api::Server::new(Customers::default()).into_service();
    let resp = service.clone().handle(new_request("GET", "/returns/4".to_owned(), vec![]).unwrap()).await;
    assert_eq!(
        String::from_utf8_lossy(resp.body().bytes()),
        r#"{"refund":4,"records":[{"uid":1,"title":"Panel","price":19.5,"tags":["gift"]}],"kind":"Refunded"}"#
    );
    let client = api::Client::new("", service).unwrap();
    let found = client.get_return(7).await.unwrap();
    assert_matches!(found, ops::get_return::Response::Ok(types::ReturnStatus::Refunded(r)) => assert_eq!(r.refund, 7));
}

async fn send(query: &str, team: &str, body: &serde_json::Value) -> api::Response {
    let mut req = new_request("POST", "/customers".to_owned(), vec![query.to_owned()]).unwrap();
    req.headers_mut().append("x-team", HeaderValue::try_from(team.to_owned()).unwrap());
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    *req.body_mut() = Body::from(serde_json::to_vec(body).unwrap());
    api::Server::new(Customers::default()).into_service().handle(req).await
}

#[tokio::test]
async fn valid_requests_reach_the_handler() {
    let r = send("limit=5", "core", &json!({"name":"Ann","tier":"gold","age":30,"score":4.5,"tags":["a","b"]})).await;
    assert_eq!(r.status().as_u16(), 201, "{}", String::from_utf8_lossy(r.body().bytes()));
}

/// Decoding stops at the first value that breaks its schema. The request is refused for that value, at its path.
#[tokio::test]
async fn the_first_violation_is_reported_with_its_path() {
    let first = async |query: &str, body: &serde_json::Value| -> serde_json::Value {
        let r = send(query, "core", body).await;
        assert_eq!(r.status().as_u16(), 400);
        let v: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
        v["errors"].clone()
    };
    let ok = json!({"name": "Ann", "tier": "gold"});
    assert_eq!(
        first("limit=0", &ok).await,
        json!([{"detail": "is less than the minimum 1", "pointer": "#/query/limit"}])
    );
    let old = json!({"name": "Ann", "tier": "gold", "age": 150, "score": 1.2});
    assert_eq!(first("limit=5", &old).await[0]["pointer"], "#/age");
}

/// An enum is closed: a value that it does not list fails to decode. The request is refused for that value alone.
#[tokio::test]
async fn an_unlisted_enum_value_is_a_bad_request() {
    let r = send("limit=5", "core", &json!({"name":"Ann","tier":"platinum","age":150})).await;
    assert_eq!(r.status().as_u16(), 400);
    let v: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
    assert_eq!(v["errors"], json!([{"detail": "is not one of `gold`, `standard`", "pointer": "#/tier"}]));
}

/// A string with a `pattern` is a type that only `TryFrom` (and decoding) builds.
/// An invalid value is refused where it is made. A request that carries one is a
/// `400` and not a list of violations.
#[tokio::test]
async fn pattern_fields_are_checked_types() {
    assert_eq!(types::CustomerName::try_from("Ann").map(types::CustomerName::into_inner), Ok("Ann".to_owned()));
    assert!(types::CustomerName::try_from("ann").is_err(), "must start with an uppercase letter");
    assert!(types::CustomerName::try_from("A").is_err(), "at least 2 characters");
    assert!(types::CustomerName::try_from("Abcdefghijk").is_err(), "at most 10 characters");
    let name = types::CustomerName::try_from("Ann").unwrap();
    assert_eq!(name.as_str(), "Ann", "derefs to `str`");
    let r = send("limit=5", "core", &json!({"name": "ann", "tier": "gold"})).await;
    assert_eq!(r.status().as_u16(), 400);
    assert!(
        String::from_utf8_lossy(r.body().bytes()).contains("does not match"),
        "{}",
        String::from_utf8_lossy(r.body().bytes())
    );
    let r = send("limit=5", "Core1", &json!({"name": "Ann", "tier": "gold"})).await;
    assert_eq!(r.status().as_u16(), 400, "the X-Team header has a pattern too");
}

#[tokio::test]
async fn one_wide_event_per_request() {
    let service = api::Server::new(Customers::default()).into_service();
    let ((), events) = wide_events::recorded(async {
        for body in [
            json!({"name": "Ann", "tier": "standard"}),
            json!({"name": "Ann", "tier": "standard", "age": 150, "score": 1.2}),
        ] {
            let mut req = new_request("POST", "/customers".to_owned(), vec![]).unwrap();
            req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            *req.body_mut() = Body::from(serde_json::to_vec(&body).unwrap());
            service.handle(req).await;
        }
    })
    .await;
    assert_eq!(events.len(), 2);
    let created = &events[0];
    assert_eq!(created["operation"], "create_customer");
    assert_eq!(created["http.route"], "/customers");
    assert_eq!(created["http.response.status_code"], 201);
    assert_eq!(created["tenant"], "acme");
    assert!(created["duration_us"].is_u64() && created["http.request.body.size"].as_u64() > Some(0));
    let refused = &events[1];
    assert_eq!(refused["http.response.status_code"], 400);
    assert_eq!(refused["error.type"], "invalid");
    assert_eq!(refused["violations"], 1);
    assert!(refused.get("tenant").is_none(), "the handler must not run");
}

#[tokio::test]
async fn pattern_properties_type_their_values() {
    let s: types::Shipment =
        serde_json::from_value(json!({"kind":"domestic","parcels":[{"fragile":true}],"scores":{"speed":3}})).unwrap();
    // `if kind == international then customs is required`: a domestic shipment is the `Else` variant.
    let types::ShipmentVariants::Else(s) = s.into_inner() else { panic!("a domestic shipment") };
    let scores = s.as_ref().scores.as_ref().expect("present");
    assert_eq!(scores.as_ref()["speed"], 3);
    let refused = shipment(&json!({"kind":"domestic","parcels":[{"fragile":true}],"scores":{"Speed":-1}})).await;
    assert_eq!(refused.status().as_u16(), 400, "key pattern and value minimum are both checked");
}

#[test]
fn an_object_that_allows_no_property_accepts_only_the_empty_object() {
    assert!(serde_json::from_value::<types::NoOptions>(json!({})).is_ok());
    assert!(serde_json::from_value::<types::NoOptions>(json!({"x": 1})).is_err());
    assert!(serde_json::from_value::<types::NoOptions>(json!([])).is_err());
}

#[tokio::test]
async fn a_schema_without_type_still_checks_and_an_invalid_default_is_not_filled_in() {
    let base = json!({"kind":"domestic","parcels":[{"fragile":true}]});
    let customers = Arc::default();
    let created = post_to(&customers, "/shipments", "application/json", serde_json::to_vec(&base).unwrap()).await;
    assert_eq!(created.status().as_u16(), 201, "no `label`: its invalid default is not filled in");
    let kept = customers.shipments.lock().unwrap().clone();
    let filled = json!({"kind":"domestic","label":"none","parcels":[{"fragile":true}]});
    assert_eq!(
        kept.iter().map(|s| serde_json::to_value(s).unwrap()).collect::<Vec<_>>(),
        [filled],
        "the default fills `label`"
    );
    let mut low = base.clone();
    low["rating"] = json!(0);
    assert_eq!(shipment(&low).await.status().as_u16(), 400, "`minimum: 1` applies to a number without `type`");
    low["rating"] = json!("any text");
    assert_eq!(shipment(&low).await.status().as_u16(), 201, "`minimum` says nothing about a string");
}

#[tokio::test]
async fn properties_without_type_hold_for_an_object_and_any_other_value_passes() {
    let with = async |meta: serde_json::Value| {
        let body = json!({"kind": "domestic", "parcels": [{"fragile": true}], "meta": meta});
        shipment(&body).await.status().as_u16()
    };
    assert_eq!(with(json!({"count": 2})).await, 201);
    assert_eq!(with(json!("free text")).await, 201, "not an object: `properties` says nothing about it");
    assert_eq!(with(json!({"count": "two"})).await, 400, "an object gets the properties");
}

#[tokio::test]
async fn the_bounds_of_a_union_branch_are_checked() {
    let customer = async |extra: serde_json::Value| {
        let mut body = json!({"name": "Ann", "tier": "standard"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        violations(&send("limit=5", "core", &body).await)
    };
    assert!(customer(json!({"loyalty": 4, "note": "fine"})).await.is_empty());
    assert!(customer(json!({"loyalty": "VIP", "note": null})).await.is_empty());
    assert_eq!(customer(json!({"loyalty": 11})).await, ["#/loyalty is greater than the maximum 10"]);
    assert_eq!(customer(json!({"loyalty": "GOLD"})).await, ["#/loyalty at most 3 characters allowed, found 4"]);
    assert_eq!(customer(json!({"note": "too long"})).await, ["#/note at most 5 characters allowed, found 8"]);
}

async fn login(body: &serde_json::Value) -> api::Response {
    post("/logins", "application/json", serde_json::to_vec(body).unwrap()).await
}

#[tokio::test]
async fn required_write_only_property_is_required_in_requests() {
    // `password` is a plain `String` in `LoginRequest`: a body without it does not decode.
    let r = login(&json!({"user": "ann"})).await;
    assert_eq!(r.status().as_u16(), 400, "{}", String::from_utf8_lossy(r.body().bytes()));
    assert!(
        String::from_utf8_lossy(r.body().bytes()).contains("password"),
        "{}",
        String::from_utf8_lossy(r.body().bytes())
    );
}

#[tokio::test]
async fn write_only_constraints_still_apply_and_read_only_may_be_omitted() {
    assert_eq!(login(&json!({"user": "ann", "password": "short"})).await.status().as_u16(), 400);
    let r = login(&json!({"user": "ann", "password": "long enough"})).await;
    assert_eq!(r.status().as_u16(), 201, "{}", String::from_utf8_lossy(r.body().bytes()));
    let back: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
    assert_eq!(back, json!({"user": "ann", "token": "t0k"}));
}

#[test]
fn a_lone_if_then_types_its_requirement() {
    // `customs` is a `String` in the `International` variant: it cannot be left out.
    let s: types::Shipment =
        serde_json::from_value(json!({"kind": "international", "customs": "cn22", "parcels": [{"fragile": true}]}))
            .unwrap();
    assert_matches!(s.as_ref(), types::ShipmentVariants::International(i) if i.as_ref().customs == "cn22");
}

async fn create_customer(body: &serde_json::Value) -> api::Response {
    post("/customers", "application/json", serde_json::to_vec(body).unwrap()).await
}

/// The own error type of the handler goes out as it is at its status.
#[tokio::test]
async fn a_typed_error_is_sent_as_it_is() {
    let r = create_customer(&json!({"name": "Taken", "tier": "standard"})).await;
    assert_eq!(
        (r.status().as_u16(), r.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or(""))),
        (409, "application/problem+json")
    );
    let body: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
    assert_eq!(body, json!({"code": "TAKEN", "status": 409, "detail": "the name is taken"}));
}

/// `Problem` requires a `code` from a closed list and accepts no other property. Honig cannot fill it for a
/// request that it refuses itself. So it answers RFC 9457 and not a body that breaks the schema. Nor does it borrow
/// `Refusal`, which `createShipment` declares and Honig can fill.
#[tokio::test]
async fn an_unfillable_error_schema_falls_back_to_rfc_9457() {
    let r = create_customer(&json!({"name": "Ann", "tier": "standard", "age": 200})).await;
    assert_eq!(
        (r.status().as_u16(), r.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or(""))),
        (400, "application/problem+json")
    );
    let body: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
    assert_eq!((body["title"].as_str(), body.get("code")), (Some("Bad Request"), None), "{body}");
    assert_eq!(violations(&r), ["#/age must be less than 150"], "{body}");
}

/// `email` and `idn-hostname` are types that only a valid value can be (`honig::EmailStr` and `api::IdnHostnameStr`). A
/// request that contains another value is refused while decoding.
#[tokio::test]
async fn mail_addresses_and_host_names_are_types() {
    let ok = json!({"name": "Ann", "tier": "standard", "email": "ann@example.com", "site": "bücher.example"});
    assert_eq!(send("limit=5", "core", &ok).await.status().as_u16(), 201);
    for (field, invalid) in [("email", "x"), ("site", "-shop-.example")] {
        let mut body = ok.clone();
        body[field] = json!(invalid);
        let r = send("limit=5", "core", &body).await;
        assert_eq!(r.status().as_u16(), 400);
        let text = String::from_utf8_lossy(r.body().bytes());
        assert!(text.contains("is not a valid") && !text.contains(invalid), "{text}");
    }
    assert!(honig::EmailStr::try_from("x").is_err(), "nor can a handler build one");
}

/// `multipleOf` on a number divides and allows 1e-9: decimal multiples a binary float cannot represent exactly pass.
#[test]
fn a_decimal_multiple_passes_although_its_float_is_inexact() {
    let price = |p: f64| serde_json::from_value::<types::Price>(json!({"amount": p})).map_err(|e| e.to_string());
    assert!(price(0.07).is_ok(), "0.07 / 0.01 is 7.000000000000001");
    assert!(price(19.99).is_ok());
    assert_eq!(price(0.015).err(), Some("is not a multiple of 0.01".to_owned()));
}

/// `error_response` maps a refusal to the schema that its operation declares, its `const` at its value, in the media
/// type that the operation declares.
#[tokio::test]
async fn a_refusal_maps_to_the_declared_schema() {
    let r = shipment(&json!({"kind": "domestic", "parcels": "none"})).await;
    assert_eq!(
        (r.status().as_u16(), r.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or(""))),
        (400, "application/problem+json")
    );
    let body: serde_json::Value = serde_json::from_slice(r.body().bytes()).unwrap();
    // The member of the wrong type is named, also inside the branch of a union.
    let detail = "/body/parcels: invalid type: expected a sequence";
    let errors = json!([{"detail": "invalid type: expected a sequence", "pointer": "#/parcels"}]);
    assert_eq!(body, json!({"detail": detail, "object": "error", "errors": errors}));
}

/// JSON Schema 2020-12 section 6.1.1: `type: null` allows only `null`. Absent, it is `None`. `null` is `Some(())`,
/// which writes `null` again. Any other value is refused.
#[test]
fn a_null_only_property_takes_only_null() {
    let decode = |body: serde_json::Value| {
        serde_json::from_value::<types::Price>(body).map(|p| p.retired).map_err(|e| e.to_string())
    };
    assert_eq!(decode(json!({})), Ok(None));
    assert_eq!(decode(json!({"retired": null})), Ok(Some(())));
    assert_eq!(decode(json!({"retired": "abc"})), Err("invalid type: string \"abc\", expected unit".to_owned()));
    let sent = types::builders::Price {}.retired(()).build().unwrap();
    assert_eq!(serde_json::to_value(&sent).unwrap(), json!({"retired": null}));
}

/// An `allOf` item whose members both declare `lines` enforces both: the field is the `allOf` of the two schemas.
/// Keywords deep inside keep their values: `type: [string, null]` still accepts a string and `null`, `maxLength` still
/// applies, and so does the `maxItems` of the second member.
#[test]
fn a_whole_checked_schema_keeps_its_deep_keywords() {
    let check = |lines: serde_json::Value| {
        serde_json::from_value::<types::Ledger>(json!({"entries": [{"id": 1, "lines": lines}]}))
            .map(drop)
            .map_err(|e| e.to_string())
    };
    assert_eq!(check(json!([{"note": "ok"}, {"note": null}])), Ok(()));
    let long = check(json!([{"note": "long"}])).expect_err("past maxLength");
    assert!(long.contains("at most 3 characters allowed, found 4"), "{long}");
    let many = check(json!([{}, {}, {}])).expect_err("past maxItems");
    assert!(many.contains("at most 2 items allowed, found 3"), "{many}");
}

/// `^(a+)+$` needs exponential time on a long value that almost matches. `handle` is a pattern type: past `maxLength`
/// it refuses the value before its pattern runs. Run, 30,001 characters would not finish.
#[test]
fn a_pattern_does_not_run_past_max_length() {
    let handle = format!("{}b", "a".repeat(30_000));
    let err = serde_json::from_value::<types::Customer>(json!({"name": "Alice", "tier": "gold", "handle": handle}))
        .unwrap_err();
    assert_eq!(err.to_string(), "at most 20 characters allowed, found 30001");
}

/// A recursive union whose branches differ in a field after the recursive one. A branch that cannot fit is skipped
/// before decoding, so depth 40 decodes in steps linear in its depth, and the stack of a test thread fits it in a
/// debug build. The items that every branch has read as a slice.
#[test]
fn a_recursive_union_decodes_in_time_linear_in_its_depth() -> Result<(), serde_json::Error> {
    let mut json = String::from(r#"{"items":[],"x":1}"#);
    for _ in 0..40 {
        json = format!(r#"{{"items":[{json}],"x":1}}"#);
    }
    let tree: types::Tree = serde_json::from_str(&json)?;
    let levels =
        std::iter::successors(Some(std::slice::from_ref(&tree)), |level| level.first().map(types::Tree::items));
    assert_eq!(levels.take_while(|level| !level.is_empty()).count(), 41);
    Ok(())
}

/// A recursive union whose branches no guard tells apart decodes the value nested in it once per branch. It decides
/// each value once, so 40 levels end at once with the error of the innermost, where each level doubled the work.
#[test]
fn a_recursive_union_decides_each_value_once() {
    let json = format!(r#"{}{{"sku":"BOOK-1"}}{}"#, r#"{"contents":"#.repeat(40), "}".repeat(40));
    let err = serde_json::from_str::<types::Bundle>(&json).unwrap_err();
    assert!(err.to_string().contains("matches 2 of `oneOf`"), "{err}");
}

/// A builder accepts raw values for its fields and parses each one. `build` returns the first that did not parse,
/// spelled as in the description: the required properties first, in the order of the description.
#[test]
fn a_builder_converts_each_field_and_returns_the_first_error() -> Result<(), Box<dyn std::error::Error>> {
    let customer =
        types::builders::Customer { name: "Anna", tier: "gold" }.age(30).email("anna@example.com").build()?;
    assert_eq!(
        (customer.name.as_str(), customer.tier, customer.age.map(types::CustomerAge::get)),
        ("Anna", types::CustomerTier::Gold, Some(30))
    );
    let err = types::builders::Customer { name: "Anna", tier: "gold" }
        .age(150)
        .email("x")
        .build()
        .expect_err("150 is past the limit");
    assert_eq!(err.to_string(), "/age: must be less than 150", "the first error");
    let err = types::builders::Customer { tier: "bronze", name: "anna" }.age(150).build().expect_err("three values");
    assert_eq!(err.violation().instance_location, "/name", "the first required property: {err}");
    let err = types::builders::Customer { name: "anna", tier: "gold" }.age(30).build().expect_err("a lowercase name");
    assert_eq!(err.violation().instance_location, "/name", "{err}");
    assert!(err.to_string().starts_with("/name: "), "{err}");
    Ok(())
}

/// A decimal is checked on its digits: `0.09999999999999999999` is below `minimum: 0.1` although its nearest `f64` is
/// `0.1`, and `100000000000000000.001` is not a multiple of `0.01` although every `f64` quotient that large is whole.
#[test]
fn decimal_keywords_are_exact() {
    let decodes = |v: &str| serde_json::from_str::<types::Exact>(v).map_err(|e| e.to_string());
    assert!(decodes(r#"{"tenth": 0.1}"#).is_ok());
    let below = decodes(r#"{"tenth": 0.09999999999999999999}"#).expect_err("below 0.1");
    assert!(below.starts_with("is less than the minimum 0.1"), "{below}");
    assert!(decodes(r#"{"cents": 100000000000000000.01}"#).is_ok());
    let past = decodes(r#"{"cents": 100000000000000000.001}"#).expect_err("not a multiple of 0.01");
    assert!(past.starts_with("is not a multiple of 0.01"), "{past}");
    assert!(decodes(r#"{"cents": 0.07}"#).is_ok(), "0.07 / 0.01 is not a whole f64");
}

/// Integer keywords are checked exactly: a bound past every value of the type refuses every value, a fractional
/// `multipleOf` accepts the integers that are multiples of it, and one past the type accepts only `0`.
#[test]
fn integer_keywords_are_exact() {
    let decodes = |v: serde_json::Value| serde_json::from_value::<types::Degenerate>(v).map_err(|e| e.to_string());
    assert!(decodes(json!({"huge": i64::MAX})).is_err(), "`minimum: 1e40` leaves no int64");
    for (fives, ok) in [(0, true), (5, true), (-15, true), (1, false), (2, false), (25, true)] {
        assert_eq!(decodes(json!({"fives": fives})).is_ok(), ok, "{fives} as a multiple of 2.5");
    }
    assert!(decodes(json!({"zero": 0})).is_ok());
    assert!(decodes(json!({"zero": 200})).is_err(), "a uint8 multiple of 1000 is 0");
    for (half, ok) in [(0, false), (1, true), (3, true), (4, false)] {
        assert_eq!(decodes(json!({"half": half})).is_ok(), ok, "{half} in [0.5, 3.5)");
    }
}

/// `additionalProperties: false` applies in every media type of a body: a field that the schema does not declare is a
/// `400` as JSON, as a form and as XML.
#[tokio::test]
async fn a_closed_object_refuses_unknown_fields_in_every_media_type() {
    let cases: [(&str, &str, &str); 3] = [
        ("application/json", r#"{"name":"a"}"#, r#"{"name":"a","extra":"b"}"#),
        ("application/x-www-form-urlencoded", "name=a", "name=a&extra=b"),
        ("application/xml", "<closed><name>a</name></closed>", "<closed><name>a</name><extra>b</extra></closed>"),
    ];
    for (media, ok, extra) in cases {
        let customers = Arc::default();
        let r = post_to(&customers, "/closed", media, ok.as_bytes().to_vec()).await;
        assert_eq!(r.status().as_u16(), 201, "{media}: {}", String::from_utf8_lossy(r.body().bytes()));
        let kept = customers.closed.lock().unwrap().clone();
        let names: Vec<_> = kept
            .into_iter()
            .map(|b| match b {
                ops::add_closed::Body::Json(c)
                | ops::add_closed::Body::XWwwFormUrlencoded(c)
                | ops::add_closed::Body::Xml(c) => c.name,
            })
            .collect();
        assert_eq!(names, ["a"], "{media}");
        let r = post("/closed", media, extra.as_bytes().to_vec()).await;
        assert_eq!(
            r.status().as_u16(),
            400,
            "{media} with an unknown field: {}",
            String::from_utf8_lossy(r.body().bytes())
        );
    }
}

/// An `anyOf` decodes as its first branch that accepts the value, keywords and all. A value that only the second branch
/// accepts decodes, and one that no branch accepts does not.
#[test]
fn an_any_of_takes_the_first_branch_that_decodes() {
    for ok in [r#""""#, r#""abc""#] {
        assert!(serde_json::from_str::<types::Slug>(ok).is_ok(), "{ok}");
    }
    assert!(serde_json::from_str::<types::Slug>(r#""ABC""#).is_err());
}

/// A `oneOf` decodes every branch and accepts a value that exactly one accepts: `ab` fits both and is refused.
#[test]
fn a_one_of_takes_a_value_that_exactly_one_branch_takes() {
    for ok in [r#""AB""#, r#""abcd""#] {
        assert!(serde_json::from_str::<types::Code>(ok).is_ok(), "{ok}");
    }
    let both = serde_json::from_str::<types::Code>(r#""ab""#).unwrap_err().to_string();
    assert!(both.contains("matches 2 of `oneOf`, not exactly one"), "{both}");
    assert!(serde_json::from_str::<types::Code>(r#""ABCD""#).is_err(), "neither");
}

/// `enum: [true]` is a constant: it decodes `true` and nothing else, with no check of the whole value.
#[test]
fn a_one_value_enum_is_a_constant() {
    assert!(serde_json::from_str::<types::AlwaysTrue>("true").is_ok());
    assert!(serde_json::from_str::<types::AlwaysTrue>("false").is_err());
    const { assert!(types::AlwaysTrue::VALUE) };
}

/// A property that two `allOf` members declare must meet both: here a string of at most 5 characters, never `null`.
/// The struct stores it as one typed field, with no check of the whole value.
#[test]
fn a_property_of_two_all_of_members_meets_both() {
    let ok: types::NarrowStamp = serde_json::from_str(r#"{"at":"12:00"}"#).expect("both pass");
    assert_eq!(ok.at.as_str(), "12:00");
    // A plain struct: no checked type around its fields.
    let built = types::NarrowStamp { at: "12:00".try_into().expect("short") };
    assert_eq!(built, ok);
    for invalid in [r#"{"at":null}"#, r#"{"at":"12:00:00"}"#, "{}"] {
        assert!(serde_json::from_str::<types::NarrowStamp>(invalid).is_err(), "{invalid}");
    }
}

/// `unevaluatedProperties` beside `anyOf` sees the properties of each branch that matches, and refuses the rest.
#[test]
fn unevaluated_properties_beside_any_of_sees_the_matching_branches() {
    let tagged = |v: serde_json::Value| serde_json::from_value::<types::Tagged>(v);
    assert!(tagged(json!({"label": "a", "colour": "red", "size": 1})).is_ok());
    assert!(tagged(json!({"label": "a", "shape": "round"})).is_err(), "a property that no branch evaluates");
}

/// `dependentRequired` over declared properties is a check of the fields: a card needs its code and its holder, which
/// may be `null` but not absent.
#[test]
fn dependent_required_is_a_check_of_the_fields() {
    let decode = |v: serde_json::Value| serde_json::from_value::<types::Payment>(v);
    assert!(decode(json!({"card": "4111", "cvc": "123", "holder": null})).is_ok());
    assert!(decode(json!({"note": "cash"})).is_ok(), "no card: nothing else is required");
    let missing = decode(json!({"card": "4111", "holder": "Ann"})).expect_err("no cvc");
    assert!(missing.to_string().contains("`cvc` is required when `card` is present"), "{missing}");
    assert!(decode(json!({"card": "4111", "cvc": "123"})).is_err(), "an absent holder is not a null one");
}

/// `propertyNames` that checks only text is a check of each name: of a map's keys, and of a struct's present
/// properties and the names it does not declare.
#[test]
fn property_names_is_a_check_of_each_name() {
    let labels = |v: serde_json::Value| serde_json::from_value::<types::Labelled>(json!({"labels": v}));
    assert!(labels(json!({"env": "prod", "team": "core"})).is_ok());
    assert!(labels(json!({"Env": "prod"})).is_err(), "not lowercase");
    assert!(labels(json!({"environment": "prod"})).is_err(), "longer than 8");
    let profile = |v: serde_json::Value| serde_json::from_value::<types::Profile>(v);
    assert!(profile(json!({"name": "Ann", "extra": 1})).is_ok());
    assert!(profile(json!({"Nick-Name": "A"})).is_err(), "a declared property whose name fails");
    assert!(profile(json!({"name": "Ann", "Other": 1})).is_err(), "a name the struct does not declare");
}

/// One `patternProperties` entry of a closed map: every name matches the pattern and every value decodes as its schema.
#[test]
fn a_closed_map_of_one_pattern_checks_names_and_values() {
    let scores = |v: serde_json::Value| serde_json::from_value::<types::Scored>(json!({"scores": v}));
    assert!(scores(json!({"alice": 3, "bob": 0})).is_ok());
    assert!(scores(json!({"Alice": 3})).is_err(), "a name the pattern does not match");
    assert!(scores(json!({"alice": -1})).is_err(), "a value below its minimum");
    assert!(scores(json!({"alice": "three"})).is_err(), "a value of another type");
}

/// Keywords without `type` apply to values of their kind: `minimum` to a number, `maxLength` to a string, nothing to a
/// boolean.
#[test]
fn keywords_without_a_type_apply_to_their_kind() {
    let loose = |v: serde_json::Value| serde_json::from_value::<types::Loose>(json!({"v": v}));
    for ok in [json!(5), json!("ab"), json!(true)] {
        assert!(loose(ok.clone()).is_ok(), "{ok}");
    }
    assert!(loose(json!(0)).is_err(), "a number below its minimum");
    assert!(loose(json!("abcd")).is_err(), "a string past its length");
}

/// Keywords of each kind beside an implied shape check the values of their kind, decoded from the text or built.
#[test]
fn keywords_beside_an_implied_shape_check_their_kind() {
    let from_text = |v: &serde_json::Value| serde_json::from_str::<types::Implied>(&v.to_string()).is_ok();
    let built = |v: &serde_json::Value| serde_json::from_value::<types::Implied>(v.clone()).is_ok();
    for ok in [json!({"name": "a"}), json!("ab"), json!(1.5), json!([1, 2]), json!(true)] {
        assert!(from_text(&ok) && built(&ok), "{ok}");
    }
    for wrong in [json!({}), json!("a"), json!(0), json!([1, 1.0])] {
        assert!(!from_text(&wrong) && !built(&wrong), "{wrong}");
    }
}

/// A `oneOf` of branches that only list `required` takes a value with exactly one of the names.
#[test]
fn exactly_one_required_name_of_a_one_of() {
    let reach = |v: serde_json::Value| serde_json::from_str::<types::Reach>(&v.to_string()).is_ok();
    assert!(reach(json!({"email": "a"})) && reach(json!({"phone": "1"})));
    assert!(!reach(json!({"email": "a", "phone": "1"})) && !reach(json!({})));
}

/// `dependentSchemas` over declared properties: when the property is present, the value decodes as the type of its
/// schema.
#[test]
fn dependent_schemas_hold_when_the_property_is_present() {
    let decode = |v: serde_json::Value| serde_json::from_value::<types::Voucher>(v);
    assert!(decode(json!({"code": "x", "amount": 50})).is_ok());
    assert!(decode(json!({"amount": 500})).is_ok(), "no code: the schema does not apply");
    let missing = decode(json!({"code": "x"})).expect_err("no amount");
    assert!(missing.to_string().contains("`code` is present"), "{missing}");
    assert!(decode(json!({"code": "x", "amount": 500})).is_err(), "an amount over 100");
}

/// `patternProperties` beside properties: each undeclared name decodes into the map of its pattern, as every pattern
/// that matches it, and `additionalProperties: false` refuses a name that none matches.
#[test]
fn settings_decode_each_name_into_its_pattern() {
    let decode = |v: serde_json::Value| serde_json::from_value::<types::Settings>(v);
    let settings = decode(json!({"name": "a", "x_a": "abc", "b_n": 2})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(settings.pattern_1.len(), 1);
    assert_eq!(settings.pattern_2.len(), 1);
    assert_eq!(serde_json::to_value(&settings).ok(), Some(json!({"name": "a", "x_a": "abc", "b_n": 2})));
    assert!(decode(json!({"x_a": "abcd"})).is_err(), "longer than the pattern's maxLength");
    assert!(decode(json!({"b_n": -1})).is_err(), "under the pattern's minimum");
    assert!(decode(json!({"other": 1})).is_err(), "a name that no pattern matches");
    // `x_n` matches both patterns: it is a string of `^x_` and an integer of `_n$`, which no value is.
    assert!(decode(json!({"x_n": "1"})).is_err(), "a name of both patterns meets both");
}

/// `minProperties` and `maxProperties` on a struct count the declared properties sent and the names it keeps.
#[test]
fn a_pair_counts_its_properties() {
    let decode = |v: serde_json::Value| serde_json::from_value::<types::Pair>(v);
    assert!(decode(json!({"a": "x", "b": "y"})).is_ok());
    assert!(decode(json!({"a": "x", "c": "z"})).is_ok(), "a kept name counts as one");
    assert!(decode(json!({"a": "x", "b": "y", "c": "z"})).is_err(), "three is more than two");
    assert!(decode(json!({})).is_err(), "none is fewer than one");
}

/// A map component with keywords of its own is a checked type: a value built in code meets them too, not only one that
/// a field decodes.
#[test]
fn a_map_component_checks_a_value_built_in_code() {
    let labels = |name: &str| std::collections::BTreeMap::from([(name.to_owned(), "x".to_owned())]);
    assert!(types::Labels::try_from(labels("red")).is_ok());
    assert!(types::Labels::try_from(labels("Red")).is_err(), "a name outside `^[a-z]+$`");
}

/// A builder checks the rules across fields too, not only each field: `build` refuses a value that breaks
/// `dependentRequired` or `not`, although every field parses.
#[test]
fn a_builder_checks_the_rules_across_fields() {
    let parcels =
        || -> types::ShipmentInternationalParcels { serde_json::from_value(json!([{"fragile": true}])).unwrap() };
    types::builders::ShipmentInternational { customs: "cn22", parcels: parcels() }.build().expect("every rule passes");
    let insured_alone =
        types::builders::ShipmentInternational { customs: "cn22", parcels: parcels() }.insured(true).build();
    assert!(insured_alone.is_err(), "dependentRequired: insured needs insurer");
    let both = types::builders::ShipmentInternational { customs: "none", parcels: parcels() }.insurer("acme").build();
    assert!(both.is_err(), "not: customs `none` together with an insurer");
}

/// A bounded integer has a `const fn new` that returns `None` outside its limits: in a constant, `expect` makes a
/// literal that breaks them a build error.
#[test]
fn a_literal_of_a_bounded_integer_is_built_in_a_constant() {
    const AGE: types::CustomerAge = types::CustomerAge::new(30).expect("within the limits");
    assert_eq!(AGE.get(), 30);
    assert_eq!(types::CustomerAge::new(-1), None);
}

/// A `pattern` beside a format is checked on the text: a uuid that does not start with `0` is refused.
#[test]
fn a_pattern_beside_a_format_is_checked() {
    let id = |text: &str| serde_json::from_value::<types::LegacyId>(serde_json::json!(text));
    assert!(id("01234567-89ab-cdef-0123-456789abcdef").is_ok());
    assert!(id("11234567-89ab-cdef-0123-456789abcdef").is_err());
}

/// A `maxLength` on base64 bytes is checked on their text before it decodes.
#[test]
fn a_length_on_base64_bytes_is_checked_on_their_text() {
    let token = |text: &str| serde_json::from_value::<types::Token>(serde_json::json!(text));
    assert!(token("QUJDRA==").is_ok(), "8 characters");
    assert!(token("QUJDREVGR0g=").is_err(), "12 characters");
}

/// A limit beside a type of yours (`x-rust-type: i64`) is checked on the JSON value before your type parses it.
#[test]
fn a_limit_beside_a_type_of_yours_is_checked() {
    let wallet = |cents: i64| serde_json::from_value::<types::Wallet>(serde_json::json!({"cents": cents}));
    assert!(wallet(100).is_ok());
    assert!(wallet(101).is_err(), "maximum 100");
}

/// An `if` passes when the property that it tests is absent, so its `then` applies: `{}` lacks `x`.
#[test]
fn an_if_on_an_absent_property_applies_its_then() {
    assert!(serde_json::from_value::<types::Kinded>(json!({})).is_err());
    assert!(serde_json::from_value::<types::Kinded>(json!({"kind": "a"})).is_err());
    assert!(serde_json::from_value::<types::Kinded>(json!({"kind": "a", "x": "1"})).is_ok());
    assert!(serde_json::from_value::<types::Kinded>(json!({"kind": "b"})).is_ok());
}

/// With two conditionals the `else` of each applies to the values of the other: `a` needs the `z` of the second.
#[test]
fn an_else_applies_beside_another_conditional() {
    let decodes = |v| serde_json::from_value::<types::TwoElses>(v).is_ok();
    assert!(!decodes(json!({"kind": "a", "x": "1"})));
    assert!(!decodes(json!({"kind": "c"})));
    assert!(decodes(json!({"kind": "a", "x": "1", "z": "1"})));
}

/// A property that the branches pin but do not require tags nothing: `{}` and `{"n": 1}` match the first branch.
#[test]
fn a_value_without_an_unrequired_tag_decodes() {
    for v in [json!({}), json!({"n": 1}), json!({"kind": "b", "n": 1})] {
        assert!(serde_json::from_value::<types::LooseKind>(v.clone()).is_ok(), "{v}");
    }
}

/// A bound past the range of the integer type compiles: every value meets it.
#[test]
fn a_bound_outside_the_integer_type_compiles() {
    assert!(types::WideMax::try_from(i32::MAX).is_ok());
    assert!(types::WideMax::new(i32::MAX).is_some());
    assert!(types::WideMin::try_from(i8::MIN).is_ok());
    assert!(types::WideByte::try_from(u8::MAX).is_ok());
}
