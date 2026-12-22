//! A lenient client (`client = { allow_unknown_values = true }`) accepts a response that contains what the server added: an enum
//! value that the description does not list and a property of a closed object. Its requests stay strict.

use e2e::v32_lenient::api::{self, operations as ops, types};
use honig::__private::new_response;
use honig::Body;
use honig::http::HeaderValue;
use honig::http::StatusCode;

/// A client whose server answers every request with `body`.
fn client_answering(body: &'static str) -> api::Client {
    api::Client::new(
        "",
        tower::service_fn(move |_: api::Request| async move {
            let mut r = new_response(StatusCode::OK);
            r.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
            *r.body_mut() = Body::from(body.as_bytes().to_vec());
            Ok::<_, std::convert::Infallible>(r)
        }),
    )
    .unwrap()
}

#[tokio::test]
async fn a_response_reads_an_added_enum_value_and_property() {
    let client = client_answering(r#"{"id":"o1","status":"archived","priority":9,"added":true}"#);
    let response = client.get_order(ops::get_order::Params::new("o1")).await.expect("it decodes");
    let ops::get_order::Response::Ok(order) = response;
    assert_eq!(order.status, types::Status::Other("archived".to_owned()));
    assert_eq!(order.priority, Some(types::OrderPriority::Other(9)));
    assert_eq!(order.status.as_str(), "archived", "it goes back as it came");
}

#[test]
fn a_request_stays_strict() {
    // The request copy is closed: it has no `Other`, and an undeclared property does not decode.
    let sent: Result<types::OrderRequest, _> = serde_json::from_str(r#"{"id":"o1","status":"archived"}"#);
    assert!(sent.is_err(), "{sent:?}");
    let added: Result<types::OrderRequest, _> = serde_json::from_str(r#"{"id":"o1","status":"open","added":1}"#);
    assert!(added.is_err(), "{added:?}");
}

#[tokio::test]
async fn a_response_reads_an_added_member_of_a_tagged_union() {
    let client = client_answering(r#"{"id":"o1","status":"open","delivery":{"kind":"drone","pad":"roof"}}"#);
    let response = client.get_order(ops::get_order::Params::new("o1")).await.expect("it decodes");
    let ops::get_order::Response::Ok(order) = response;
    let delivery = order.delivery.expect("it has a delivery");
    let added = serde_json::json!({"kind": "drone", "pad": "roof"});
    assert_eq!(delivery.as_ref(), &types::DeliveryVariants::Other(added.clone()));
    assert_eq!(serde_json::to_value(&delivery).unwrap(), added, "it goes back as it came");
}

#[test]
fn a_response_without_a_tag_still_fails() {
    let read: Result<types::Order, _> =
        serde_json::from_str(r#"{"id":"o1","status":"open","delivery":{"pad":"roof"}}"#);
    assert!(read.is_err(), "{read:?}");
}

#[test]
fn a_request_refuses_an_added_member_of_a_tagged_union() {
    let sent: Result<types::OrderRequest, _> =
        serde_json::from_str(r#"{"id":"o1","status":"open","delivery":{"kind":"drone","pad":"roof"}}"#);
    assert!(sent.is_err(), "{sent:?}");
}

/// A string enum turns into its text with `.into()` and lends it with `as_ref()`, as a checked string does. A value of
/// an open enum that the description does not list keeps its own text.
#[test]
fn a_string_enum_converts_into_its_text() {
    let take = |s: String| s;
    let owned = |s: &dyn AsRef<str>| s.as_ref().to_owned();
    assert_eq!(take(types::StatusRequest::Open.into()), "open");
    assert_eq!(owned(&types::StatusRequest::Closed), "closed");
    assert_eq!(take(types::Status::from("archived").into()), "archived");
    assert_eq!(owned(&types::Status::from("archived")), "archived");
    assert_eq!(take(::honig::DateTimeStr::try_from("2024-06-19T08:30:06Z").unwrap().into()), "2024-06-19T08:30:06Z");
}

/// A status that the operation does not declare keeps its headers: a `429` tells the client when to try again.
#[tokio::test]
async fn an_undeclared_status_keeps_its_headers() {
    let client = api::Client::new(
        "",
        tower::service_fn(|_: api::Request| async {
            let mut r = new_response(StatusCode::TOO_MANY_REQUESTS);
            r.headers_mut().insert("retry-after", HeaderValue::from_static("60"));
            Ok::<_, std::convert::Infallible>(r)
        }),
    )
    .unwrap();
    let got = client.get_order(ops::get_order::Params::new("o1")).await;
    let Err(api::ClientError::UnexpectedStatus { status, headers, .. }) = got else { panic!("{got:?}") };
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers["retry-after"], "60");
}

/// A branch of a checked union converts into it with `into`: no other branch can match it, so it needs no check. The
/// union sends it as the branch.
#[test]
fn a_branch_converts_into_its_union() {
    let delivery: types::DeliveryRequest = types::builders::Pickup { kind: "pickup", store: "north" }.build().into();
    let sent = serde_json::json!({"kind": "pickup", "store": "north"});
    assert_eq!(serde_json::to_value(&delivery).unwrap(), sent);
}
