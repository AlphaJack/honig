//! Hand-written checks for the `xml` fixture: 3.2 `nodeType: cdata` and `none`, and XML bodies that are a list or a
//! value inside one root element.

use crate::support;

use e2e::v32_xml::api::{self, operations as ops, types};
use honig::__private::Message;
use honig::__private::new_request;
use honig::__private::new_response;
use honig::__private::xml_decode;
use honig::__private::xml_encode;
use honig::Body;
use honig::Rejection;
use honig::http::HeaderValue;
use honig::http::Request;
use honig::http::StatusCode;
use std::sync::Arc;

#[test]
fn cdata_and_inline_nodes_on_the_wire() {
    let shipment = types::Shipment::builder()
        .id(1)
        .recipient("Ann")
        .parcels(vec![])
        .note(types::Note::new("<b>keep</b> ]]> upright"))
        .customs(types::Customs::builder().tariff("0409").pieces(12).build())
        .build();
    let wire = String::from_utf8(xml_encode(&shipment).expect("encodes")).expect("utf-8");
    assert!(wire.contains("<note><![CDATA[<b>keep</b> ]]]]><![CDATA[> upright]]></note>"), "{wire}");
    assert!(wire.contains("<tariff>0409</tariff><pieces>12</pieces>") && !wire.contains("<customs"), "inline: {wire}");
    let back: types::Shipment = xml_decode(Some(200), wire.as_bytes()).expect("decodes");
    assert_eq!(back.note, shipment.note);
    assert_eq!(back.customs, shipment.customs);
}

/// Stores nothing: answers `create_shipment` with the shipment it got, in the media type `Accept` chose, and keeps that
/// media type. Lists the parcels up to the limit asked and counts the labels it gets. Answers `get_shipment` with the shared `NotFound`.
#[derive(Default)]
struct Shipments(std::sync::Mutex<Option<ops::create_shipment::MediaType>>);

impl api::Api for Shipments {
    /// Answers with the message. Names in `x-rejection` whether the body was no XML (`decode`) or broke the schema.
    fn error_response(rejection: api::RejectedRequest) -> api::Response {
        let kind = if matches!(rejection.rejection, Rejection::Decode(_)) {
            "decode"
        } else if matches!(rejection.rejection, Rejection::Invalid(_)) {
            "invalid"
        } else {
            "other"
        };
        let mut r = rejection.json(&types::Problem::new(rejection.message()));
        r.headers_mut().insert("x-rejection", HeaderValue::from_static(kind));
        r
    }

    async fn create_shipment(
        &self,
        req: ops::create_shipment::Request,
    ) -> Result<ops::create_shipment::Response, api::ApiError> {
        *self.0.lock().unwrap() = Some(req.params.media_type);
        Ok(ops::create_shipment::Response::Created(req.params.body))
    }

    async fn list_parcels(
        &self,
        req: ops::list_parcels::Request,
    ) -> Result<ops::list_parcels::Response, api::ApiError> {
        let limit = req.params.limit.map_or(usize::MAX, |l| usize::try_from(l.get()).expect("a small limit"));
        Ok(ops::list_parcels::Response::Ok(parcels().into_iter().take(limit).collect()))
    }

    async fn label_parcels(
        &self,
        req: ops::label_parcels::Request,
    ) -> Result<ops::label_parcels::Response, api::ApiError> {
        Ok(ops::label_parcels::Response::Ok(i64::try_from(req.params.body.len()).expect("a few labels")))
    }

    async fn get_shipment(
        &self,
        req: ops::get_shipment::Request,
    ) -> Result<ops::get_shipment::Response, api::ApiError> {
        Ok(ops::get_shipment::Response::NotFound(types::Problem::new(format!("no shipment {}", req.params.id))))
    }
}

fn shipment() -> types::Shipment {
    serde_json::from_value(serde_json::json!({"id": 1, "recipient": "Ann", "parcels": []})).expect("a shipment")
}

/// The request that the generated client sends for `create_shipment` with `accept` in place of its own `Accept`.
async fn request(accept: &str) -> api::Request {
    let sent = Arc::new(std::sync::Mutex::new(None));
    let keep = Arc::clone(&sent);
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            *keep.lock().unwrap() = Some(req);
            std::future::ready(new_response(StatusCode::INTERNAL_SERVER_ERROR))
        }),
    )
    .unwrap();
    client.create_shipment(ops::create_shipment::Params::new(shipment())).await.ok();
    let mut req = sent.lock().unwrap().take().expect("sent");
    req.headers_mut().remove("accept");
    req.headers_mut().append("accept", HeaderValue::try_from(accept.to_owned()).unwrap());
    req
}

async fn served(accept: &str) -> api::Response {
    let service = api::Server::new(Shipments::default()).into_service();
    service.handle(request(accept).await).await
}

/// One `Shipment` in either media type. The server writes the one that `Accept` prefers. 406 when it accepts neither.
#[tokio::test]
async fn the_server_writes_the_media_type_accept_prefers() {
    assert_eq!(
        served("application/xml").await.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or("")),
        "application/xml"
    );
    assert_eq!(
        served("application/json").await.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or("")),
        "application/json"
    );
    assert_eq!(
        served("application/xml;q=0.1, application/json")
            .await
            .headers()
            .get("content-type")
            .map_or("", |v| v.to_str().unwrap_or("")),
        "application/json"
    );
    assert_eq!(
        served("*/*").await.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or("")),
        "application/xml",
        "a tie goes to the description's order"
    );
    assert_eq!(served("text/html").await.status().as_u16(), 406);
}

/// The handler sees in `params.media_type` the media type that `Accept` chose. Its answer is written in it.
#[tokio::test]
async fn the_handler_sees_the_media_type_accept_chose() {
    for (accept, want) in [
        ("application/xml", ops::create_shipment::MediaType::Xml),
        ("application/json", ops::create_shipment::MediaType::Json),
    ] {
        let seen = Arc::new(Shipments::default());
        let service = api::Server::new(Arc::clone(&seen)).into_service();
        service.handle(request(accept).await).await;
        assert_eq!(*seen.0.lock().unwrap(), Some(want), "{accept}");
    }
}

/// A body that is no XML text reaches `error_response` as `Decode`: broken tags, an early end, invalid UTF-8. XML that
/// misses a required element is `Invalid`.
#[tokio::test]
async fn a_body_that_is_not_xml_is_a_decode_rejection() {
    for (method, path, body, kind) in [
        ("POST", "/shipments", b"<shipment><id>1</recipient>".as_slice(), "decode"),
        ("POST", "/shipments", b"<shipment><id>1</id>".as_slice(), "decode"),
        ("POST", "/shipments", b"<shipment><recipient>\xff</recipient></shipment>".as_slice(), "decode"),
        ("PUT", "/parcels", b"<labels><label>a</labels>".as_slice(), "decode"),
        ("POST", "/shipments", b"<shipment><recipient>Ann</recipient></shipment>".as_slice(), "invalid"),
    ] {
        let mut req = new_request(method, path.to_owned(), vec![]).unwrap();
        req.headers_mut().insert("content-type", HeaderValue::from_static("application/xml"));
        *req.body_mut() = Body::from(body.to_vec());
        let r = api::Server::new(Shipments::default()).into_service().handle(req).await;
        let sent = String::from_utf8_lossy(body);
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{sent}");
        assert_eq!(r.headers().get("x-rejection").map(HeaderValue::as_bytes), Some(kind.as_bytes()), "{sent}");
    }
}

/// The client prefers a media type, accepts the other and decodes the same `Shipment` from either.
#[tokio::test]
async fn the_client_reads_one_type_from_either_media_type() {
    for (media, accept) in [
        (ops::create_shipment::MediaType::Xml, "application/xml, application/json;q=0.9"),
        (ops::create_shipment::MediaType::Json, "application/json, application/xml;q=0.9"),
    ] {
        let service = api::Server::new(Shipments::default()).into_service();
        let client = api::Client::new(
            "",
            support::loopback(move |req: api::Request| {
                assert_eq!(
                    req.headers().get("accept").and_then(|v| v.to_str().ok()),
                    Some(accept),
                    "the client prefers the media type it was given"
                );
                service.handle(req)
            }),
        )
        .unwrap();
        let params = ops::create_shipment::Params::new(shipment()).media_type(media);
        let created = client.create_shipment(params).await.unwrap();
        assert_eq!(created, ops::create_shipment::Response::Created(shipment()), "{media:?}");
    }
}

fn parcels() -> Vec<types::Parcel> {
    vec![types::Parcel::builder().name("Acacia honey").grams(500).build(), types::Parcel::new("Honeycomb")]
}

/// The body that the server sends for `request`.
async fn answer(request: api::Request) -> String {
    let response = api::Server::new(Shipments::default()).into_service().handle(request).await;
    let body = response.into_body().collect().await.expect("a body");
    String::from_utf8(body.to_vec()).expect("utf-8")
}

/// A list goes out as one element per item inside the root, and a value as the text of the root.
#[tokio::test]
async fn a_list_and_a_value_travel_inside_their_root_element() {
    let listed = answer(Request::get("/parcels").body(Body::default()).unwrap()).await;
    assert_eq!(
        listed,
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?><parcels><parcel><name>Acacia honey</name><grams>500</grams>"#,
            "</parcel><parcel><name>Honeycomb</name></parcel></parcels>"
        )
    );
    let labels = "<labels><label>fragile</label><label>this side up</label></labels>";
    let request = Request::put("/parcels")
        .header("content-type", "application/xml")
        .body(Body::from(labels.as_bytes().to_vec()))
        .unwrap();
    assert_eq!(answer(request).await, r#"<?xml version="1.0" encoding="UTF-8"?><labelled>2</labelled>"#);
}

/// The client sends a list and decodes a list and a value. A root of another name decodes too.
#[tokio::test]
async fn the_client_sends_and_reads_a_list_and_a_value() {
    let service = api::Server::new(Shipments::default()).into_service();
    let client = api::Client::new("", support::loopback(move |req| service.handle(req))).unwrap();
    let listed = client.list_parcels(ops::list_parcels::Params::builder().build().unwrap()).await.unwrap();
    assert_eq!(listed, ops::list_parcels::Response::Ok(parcels()));
    let first = client.list_parcels(ops::list_parcels::Params::builder().limit(1).build().unwrap()).await.unwrap();
    assert_eq!(first, ops::list_parcels::Response::Ok(parcels()[..1].to_vec()));
    let labels = vec!["fragile".to_owned(), "this side up".to_owned(), String::new()];
    let labelled = client.label_parcels(ops::label_parcels::Params::new(labels)).await.unwrap();
    assert_eq!(labelled, ops::label_parcels::Response::Ok(3));
    let other = api::Client::new(
        "",
        support::loopback(|_| async {
            let mut response = new_response(StatusCode::OK);
            let body = "<shipment><parcel><name>Honeycomb</name></parcel></shipment>";
            Message::set_body(&mut response, "application/xml", body.as_bytes().to_vec());
            response
        }),
    )
    .unwrap()
    .list_parcels(ops::list_parcels::Params::builder().build().unwrap())
    .await
    .unwrap();
    assert_eq!(other, ops::list_parcels::Response::Ok(vec![types::Parcel::new("Honeycomb")]));
}

/// The status and the `Content-Type` of `get_shipment` for `accept`.
async fn not_found(accept: &str) -> (u16, String) {
    let request = Request::get("/shipments/7").header("accept", accept).body(Body::default()).unwrap();
    let resp = api::Server::new(Shipments::default()).into_service().handle(request).await;
    let body = String::from_utf8_lossy(resp.body().bytes());
    assert!(body.contains("no shipment 7"), "{body}");
    (resp.status().as_u16(), resp.headers()["content-type"].to_str().unwrap().to_owned())
}

/// A shared response with one schema in several media types is that type, encoded in the media type that `Accept`
/// chose: XML for `application/xml`, the first one for a media type of the success that it does not declare.
#[tokio::test]
async fn a_shared_response_goes_out_in_the_chosen_media_type() {
    assert_eq!(not_found("application/xml").await, (404, "application/xml".to_owned()));
    assert_eq!(not_found("application/json").await, (404, "application/json".to_owned()));
    assert_eq!(not_found("text/plain").await, (404, "application/json".to_owned()), "the first one of the 404");
}
