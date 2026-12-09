//! Hand-written checks for the `xml` fixture: 3.2 `nodeType: cdata` and `none`, and XML bodies that are a list or a
//! value inside one root element.

mod support;

use e2e::v32_xml::api::{self, operations as ops, types};
use honig::__private::Message;
use honig::__private::new_response;
use honig::__private::xml_decode;
use honig::__private::xml_encode;
use honig::Body;
use honig::http::HeaderValue;
use honig::http::Request;
use honig::http::StatusCode;
use std::sync::Arc;

#[test]
fn cdata_and_inline_nodes_on_the_wire() {
    let shipment = types::Shipment {
        id: 1,
        service: None,
        recipient: "Ann".to_owned(),
        company: api::Nullable::Absent,
        parcels: vec![],
        labels: None,
        fee: None,
        next: None,
        note: Some(types::Note { format: None, text: "<b>keep</b> ]]> upright".to_owned() }),
        customs: Some(types::Customs { tariff: "0409".to_owned(), pieces: Some(12) }),
    };
    let wire = String::from_utf8(xml_encode(&shipment).expect("encodes")).expect("utf-8");
    assert!(wire.contains("<note><![CDATA[<b>keep</b> ]]]]><![CDATA[> upright]]></note>"), "{wire}");
    assert!(wire.contains("<tariff>0409</tariff><pieces>12</pieces>") && !wire.contains("<customs"), "inline: {wire}");
    let back: types::Shipment = xml_decode(Some(200), wire.as_bytes()).expect("decodes");
    assert_eq!(back.note, shipment.note);
    assert_eq!(back.customs, shipment.customs);
}

/// Stores nothing: answers `create_shipment` with the shipment it got, in the media type `Accept` chose, and keeps that
/// media type. Lists the parcels and counts the labels it gets. Answers `get_shipment` with the shared `NotFound`.
#[derive(Default)]
struct Shipments(std::sync::Mutex<Option<ops::create_shipment::Media>>);

impl api::Api for Shipments {
    fn error_response(rejection: api::RejectedRequest) -> api::Response {
        rejection.json(&types::Problem::new(rejection.message()))
    }

    async fn create_shipment(
        &self,
        req: ops::create_shipment::HandlerRequest,
    ) -> Result<ops::create_shipment::Response, api::ApiError> {
        *self.0.lock().unwrap() = Some(req.params.media);
        Ok(ops::create_shipment::Response::Created(req.params.body))
    }

    async fn list_parcels(
        &self,
        _: ops::list_parcels::HandlerRequest,
    ) -> Result<ops::list_parcels::Response, api::ApiError> {
        Ok(ops::list_parcels::Response::Ok(parcels()))
    }

    async fn label_parcels(
        &self,
        req: ops::label_parcels::HandlerRequest,
    ) -> Result<ops::label_parcels::Response, api::ApiError> {
        Ok(ops::label_parcels::Response::Ok(i64::try_from(req.params.body.len()).expect("a few labels")))
    }

    async fn get_shipment(
        &self,
        _: ops::get_shipment::HandlerRequest,
    ) -> Result<ops::get_shipment::Response, api::ApiError> {
        Ok(ops::get_shipment::Response::NotFound(types::Problem::new("no such shipment")))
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

/// The handler sees in `params.media` the media type that `Accept` chose. Its answer is written in it.
#[tokio::test]
async fn the_handler_sees_the_media_type_accept_chose() {
    for (accept, want) in
        [("application/xml", ops::create_shipment::Media::Xml), ("application/json", ops::create_shipment::Media::Json)]
    {
        let seen = Arc::new(Shipments::default());
        let service = api::Server::new(Arc::clone(&seen)).into_service();
        service.handle(request(accept).await).await;
        assert_eq!(*seen.0.lock().unwrap(), Some(want), "{accept}");
    }
}

/// The client prefers a media type, accepts the other and decodes the same `Shipment` from either.
#[tokio::test]
async fn the_client_reads_one_type_from_either_media_type() {
    for (media, accept) in [
        (ops::create_shipment::Media::Xml, "application/xml, application/json;q=0.9"),
        (ops::create_shipment::Media::Json, "application/json, application/xml;q=0.9"),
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
        let params = ops::create_shipment::Params::new(shipment()).media(media);
        let created = client.create_shipment(params).await.unwrap();
        assert_eq!(created, ops::create_shipment::Response::Created(shipment()), "{media:?}");
    }
}

fn parcels() -> Vec<types::Parcel> {
    vec![
        types::Parcel { name: "Acacia honey".to_owned(), grams: Some(500) },
        types::Parcel { name: "Honeycomb".to_owned(), grams: None },
    ]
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
    let listed = client.list_parcels().await.unwrap();
    assert_eq!(listed, ops::list_parcels::Response::Ok(parcels()));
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
    .list_parcels()
    .await
    .unwrap();
    assert_eq!(
        other,
        ops::list_parcels::Response::Ok(vec![types::Parcel { name: "Honeycomb".to_owned(), grams: None }])
    );
}

/// The status and the `Content-Type` of `get_shipment` for `accept`.
async fn not_found(accept: &str) -> (u16, String) {
    let request = Request::get("/shipments/7").header("accept", accept).body(Body::default()).unwrap();
    let resp = api::Server::new(Shipments::default()).into_service().handle(request).await;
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
