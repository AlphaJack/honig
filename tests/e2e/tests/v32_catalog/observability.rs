//! Observability: one wide event per request, from the span of the request and the fields that your handlers and
//! layers add to it.

use honig::__private::new_request;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use shop::api::internal::{self as api, operations as ops, types};
use shop::telemetry::WideEvents;

use super::Shop;
use crate::wide_events::recorded;

#[tokio::test]
async fn every_request_has_one_wide_event() {
    let service = api::Server::new(Shop::default()).into_service();
    let client = api::Client::new("", service).unwrap().with_bearer("secret");
    let (_, records) =
        recorded(async move { client.get_product(ops::get_product::Params::new(7)).await.unwrap() }).await;
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["operation"], "get_product");
    assert_eq!(records[0]["http.route"], "/products/{productId}");
    assert_eq!(records[0]["http.response.status_code"], 404);
}

/// A layer that adds the tenant of each request to its wide event. A handler does the same with the same line.
fn record_tenant(req: api::OperationRequest<Shop>) -> api::OperationRequest<Shop> {
    let tenant = req.headers().get("x-tenant").and_then(|v| v.to_str().ok()).unwrap_or("none");
    tracing::info!(tenant);
    req
}

#[tokio::test]
async fn a_layer_adds_a_field_to_the_event() {
    let service = api::Server::new(Shop::default())
        .operation_layer(tower::util::MapRequestLayer::new(record_tenant))
        .into_service();
    let client = api::Client::new("", service).unwrap().with_bearer("secret");
    let (_, records) =
        recorded(async move { client.get_product(ops::get_product::Params::new(7)).await.unwrap() }).await;
    assert_eq!(records[0]["tenant"], "none");
}

/// One JSON line per request, and the spans exported through OpenTelemetry. The span of a request continues the trace
/// that its `traceparent` names. The requests of the client carry the ones of the current span.
fn telemetry() -> impl tracing::Subscriber {
    use opentelemetry::trace::TracerProvider as _;
    use tracing_subscriber::layer::SubscriberExt as _;
    let wide_events = WideEvents::new(|line| println!("{line}"), Duration::from_millis(100), 10);
    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder().build();
    let exported = tracing_opentelemetry::layer().with_tracer(provider.tracer("shop"));
    tracing_subscriber::registry().with(wide_events).with(exported)
}

#[test]
fn the_telemetry_records_a_request_span() {
    let ((), records) = tracing::subscriber::with_default(telemetry(), || {
        honig::block_on(recorded(async { tracing::info_span!("elsewhere").in_scope(|| ()) }))
    });
    assert!(records.is_empty(), "a span of another name is no request: {records:?}");
}

fn trace_id(span: &tracing::Span) -> opentelemetry::trace::TraceId {
    use opentelemetry::trace::TraceContextExt as _;
    use tracing_opentelemetry::OpenTelemetrySpanExt as _;
    span.context().span().span_context().trace_id()
}

#[tokio::test]
async fn a_request_continues_the_callers_trace() {
    use tracing::Instrument as _;
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let service = api::Server::new(Shop::default())
        .operation_layer(tower::filter::FilterLayer::new(move |req: api::OperationRequest<Shop>| {
            if let Ok(mut seen) = record.lock() {
                *seen = Some(trace_id(&tracing::Span::current()));
            }
            Ok::<_, api::ApiError>(req)
        }))
        .into_service();
    let client = api::Client::new(
        "",
        crate::support::loopback(move |req: api::Request| {
            assert!(
                req.headers().get("traceparent").and_then(|v| v.to_str().ok()).is_some_and(|p| p.starts_with("00-"))
            );
            assert!(req.headers().get("tracestate").is_none(), "an empty trace state is not sent");
            // Under a root span of its own as a server on another host is. Only the header links the two.
            service.handle(req).instrument(tracing::info_span!(parent: None, "elsewhere"))
        }),
    )
    .unwrap()
    .with_bearer("secret");
    let (sender, _) = recorded(async {
        let checkout = tracing::info_span!("checkout");
        let sender = trace_id(&checkout);
        client.get_product(ops::get_product::Params::new(7)).instrument(checkout).await.unwrap();
        sender
    })
    .await;
    assert_eq!(*seen.lock().unwrap(), Some(sender));
}

/// A response names the trace of its request in `server-timing`, so a client can quote it: the trace of the
/// `traceparent` that the request sent, with the span of the server.
#[tokio::test]
async fn a_response_names_its_trace_in_server_timing() {
    let service = api::Server::new(Shop::default()).into_service();
    let sent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let mut req = new_request("GET", "/products/7".to_owned(), vec![]).unwrap();
    req.headers_mut().insert("traceparent", HeaderValue::from_static(sent));
    req.headers_mut().insert("authorization", HeaderValue::from_static("Bearer secret"));
    let (resp, _) = recorded(service.handle(req)).await;
    let timing = resp.headers().get("server-timing").and_then(|v| v.to_str().ok()).unwrap_or_default();
    assert!(timing.starts_with("trace;desc=00-4bf92f3577b34da6a3ce929d0e0e4736-"), "{timing}");
    assert!(!timing.contains("00f067aa0ba902b7"), "the span is the server's own: {timing}");
}

/// A `verify_` check and an operation layer run in the span of the request, as the handler and `error_response` do:
/// `honig::trace_id` returns the trace that the request's `traceparent` names in each.
#[tokio::test]
async fn the_checks_and_the_layers_of_a_request_see_its_trace() {
    let trace = "4bf92f3577b34da6a3ce929d0e0e4736";
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    // The check's user is the trace it sees, and `list_products` answers it in `x-next`.
    let service = api::Server::new(super::auth::Server(|_, _| honig::trace_id()))
        .operation_layer(tower::filter::FilterLayer::new(move |req: api::OperationRequest<super::auth::Server>| {
            if let Ok(mut seen) = record.lock() {
                *seen = honig::trace_id();
            }
            Ok::<_, api::ApiError>(req)
        }))
        .into_service();
    let mut req = new_request("GET", "/products".to_owned(), vec![]).unwrap();
    let parent = HeaderValue::try_from(format!("00-{trace}-00f067aa0ba902b7-01")).unwrap();
    req.headers_mut().insert("traceparent", parent);
    req.headers_mut().insert("authorization", HeaderValue::from_static("Bearer secret"));
    let (resp, _) = recorded(service.handle(req)).await;
    assert_eq!(resp.headers().get("x-next").and_then(|v| v.to_str().ok()), Some(trace));
    assert_eq!(seen.lock().unwrap().as_deref(), Some(trace));
}

/// An axum router whose every path reaches the server: an undeclared one gets its 404 in the error schema and a wide
/// event. Routes of your own added with `.route(..)` still win over the fallback.
fn api_as_fallback() -> axum::Router {
    let service = api::Server::new(Shop::default()).into_service();
    axum::Router::new().fallback_service(service)
}

#[tokio::test]
async fn an_undeclared_path_under_axum_has_a_wide_event_through_the_fallback() {
    use tower::ServiceExt as _;
    let req = http::Request::get("/nowhere").header("host", "localhost").body(axum::body::Body::empty()).unwrap();
    let (resp, records) = recorded(async move { api_as_fallback().oneshot(req).await.unwrap() }).await;
    assert_eq!(resp.status(), 404);
    assert_eq!(
        (&records[0]["error.type"], &records[0]["http.response.status_code"]),
        (&"not_found".into(), &404.into())
    );
    assert!(records[0].get("operation").is_none(), "{records:?}");
    let declared =
        http::Request::get("/products/7").header("host", "localhost").body(axum::body::Body::empty()).unwrap();
    let resp = api_as_fallback().oneshot(declared).await.unwrap();
    assert_ne!(resp.status(), 404, "a declared path reaches its operation");
}

/// The event records why the request was refused and the body of the error. A layer's 401 is `unauthorized`.
#[tokio::test]
async fn the_event_records_the_reason_and_the_body_of_a_refusal() {
    let refusing = tower::filter::FilterLayer::new(|_: api::OperationRequest<Shop>| {
        Err::<api::OperationRequest<Shop>, _>(api::ApiError::new(
            StatusCode::UNAUTHORIZED,
            &types::Error::new("expired session"),
        ))
    });
    let service = api::Server::new(Shop::default()).operation_layer(refusing).into_service();
    let client = api::Client::new("", service).unwrap().with_bearer("secret");
    let (_, records) =
        recorded(async move { client.get_product(ops::get_product::Params::new(7)).await.unwrap_err() }).await;
    assert_eq!(records[0]["error.type"], "unauthorized");
    assert_eq!(records[0]["error.detail"], r#"{"message":"expired session"}"#);
    assert_eq!(records[0]["http.response.status_code"], 401);
}
