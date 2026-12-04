//! Hand-written checks for the `xml-roots` fixture: XML bodies that are a list or a value inside one root element.

mod support;

use e2e::v32_xml_roots::api::{self, operations as ops, types};
use honig::__private::new_response;
use honig::Body;
use honig::Message;
use honig::http::Request;

fn parcels() -> Vec<types::Parcel> {
    vec![
        types::Parcel { name: "Acacia honey".to_owned(), grams: Some(500) },
        types::Parcel { name: "Honeycomb".to_owned(), grams: None },
    ]
}

/// Lists the parcels and counts the labels it gets.
struct Parcels;

impl api::Api for Parcels {
    async fn list_parcels(&self, _: &api::Context<'_>) -> Result<ops::list_parcels::Response, api::ApiError> {
        Ok(ops::list_parcels::Response::Ok(parcels()))
    }

    async fn label_parcels(
        &self,
        p: ops::label_parcels::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::label_parcels::Response, api::ApiError> {
        Ok(ops::label_parcels::Response::Ok(i64::try_from(p.body.len()).expect("a few labels")))
    }
}

/// The body that the server sends for `request`.
async fn answer(request: api::Request) -> String {
    let response = api::Server::new(Parcels).into_service().handle(request).await;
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
    let service = api::Server::new(Parcels).into_service();
    let client = api::Client::new(support::loopback(move |req| service.handle(req)));
    let listed = client.list_parcels().await.unwrap();
    assert_eq!(listed, ops::list_parcels::Response::Ok(parcels()));
    let labels = vec!["fragile".to_owned(), "this side up".to_owned(), String::new()];
    let labelled = client.label_parcels(ops::label_parcels::Params::new(labels)).await.unwrap();
    assert_eq!(labelled, ops::label_parcels::Response::Ok(3));
    let other = api::Client::new(support::loopback(|_| async {
        let mut response = new_response(200);
        let body = "<shipment><parcel><name>Honeycomb</name></parcel></shipment>";
        Message::set_body(&mut response, "application/xml", body.as_bytes().to_vec());
        response
    }))
    .list_parcels()
    .await
    .unwrap();
    assert_eq!(
        other,
        ops::list_parcels::Response::Ok(vec![types::Parcel { name: "Honeycomb".to_owned(), grams: None }])
    );
}
