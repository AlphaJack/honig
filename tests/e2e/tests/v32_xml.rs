//! Hand-written checks for the `xml` fixture: 3.2 `nodeType: cdata` and `none`.

mod support;

use e2e::v32_xml::api::{self, operations as ops, types};
use honig::__private::new_response;
use honig::__private::xml_decode;
use honig::__private::xml_encode;
use honig::http::HeaderValue;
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

/// Stores nothing: answers `create_shipment` with the shipment it got. The server writes it in the media type `Accept` chose.
struct Shipments;

impl api::Api for Shipments {
    async fn create_shipment(
        &self,
        p: ops::create_shipment::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::create_shipment::Response, api::ApiError> {
        Ok(ops::create_shipment::Response::Created(p.body))
    }
}

fn shipment() -> types::Shipment {
    serde_json::from_value(serde_json::json!({"id": 1, "recipient": "Ann", "parcels": []})).expect("a shipment")
}

/// The request that the generated client sends for `create_shipment` with `accept` in place of its own `Accept`.
async fn request(accept: &str) -> api::Request {
    let sent = Arc::new(std::sync::Mutex::new(None));
    let keep = Arc::clone(&sent);
    let client = api::Client::new(support::loopback(move |req: api::Request| {
        *keep.lock().unwrap() = Some(req);
        std::future::ready(new_response(500))
    }));
    let _ = client.create_shipment(ops::create_shipment::Params::new(shipment())).await;
    let mut req = sent.lock().unwrap().take().expect("sent");
    req.headers_mut().remove("accept");
    req.headers_mut().append("accept", HeaderValue::try_from(accept.to_owned()).unwrap());
    req
}

async fn served(accept: &str) -> api::Response {
    let service = api::Server::new(Shipments).into_service();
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

/// Keeps the media type the server handed `create_shipment` in `params.media`.
#[derive(Default)]
struct MediaSeen(std::sync::Mutex<Option<ops::create_shipment::Media>>);

impl api::Api for MediaSeen {
    async fn create_shipment(
        &self,
        p: ops::create_shipment::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::create_shipment::Response, api::ApiError> {
        *self.0.lock().unwrap() = Some(p.media);
        Ok(ops::create_shipment::Response::Created(p.body))
    }
}

/// The handler sees in `params.media` the media type that `Accept` chose. Its answer is written in it.
#[tokio::test]
async fn the_handler_sees_the_media_type_accept_chose() {
    for (accept, want) in
        [("application/xml", ops::create_shipment::Media::Xml), ("application/json", ops::create_shipment::Media::Json)]
    {
        let seen = Arc::new(MediaSeen::default());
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
        let service = api::Server::new(Shipments).into_service();
        let client = api::Client::new(support::loopback(move |req: api::Request| {
            assert_eq!(
                req.headers().get("accept").and_then(|v| v.to_str().ok()),
                Some(accept),
                "the client prefers the media type it was given"
            );
            service.handle(req)
        }));
        let params = ops::create_shipment::Params { media, ..ops::create_shipment::Params::new(shipment()) };
        let created = client.create_shipment(params).await.unwrap();
        assert_eq!(created, ops::create_shipment::Response::Created(shipment()), "{media:?}");
    }
}
