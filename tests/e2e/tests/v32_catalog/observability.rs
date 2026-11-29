//! Observability: one wide event per request with fields that your handlers and layers add.

use honig::http::StatusCode;
use std::sync::{Arc, Mutex};

use e2e::v32_catalog::api::{self, operations as ops};

use super::Catalog;

/// A client of a server whose wide events go to `lines` as JSON.
fn logged(lines: Arc<Mutex<Vec<String>>>) -> api::Client<impl api::Transport> {
    let service = tower::ServiceBuilder::new()
        .map_response(move |resp: api::Response| {
            if let (Some(event), Ok(mut lines)) = (resp.extensions().get::<api::RequestEvent>(), lines.lock()) {
                lines.push(event.to_json());
            }
            resp
        })
        .service(api::Server::new(Catalog::default()).into_service());
    api::Client::new(service).with_api_key("secret")
}

#[tokio::test]
async fn every_request_logs_one_event() {
    let lines = Arc::new(Mutex::new(vec![]));
    let client = logged(Arc::clone(&lines));
    client.get_product(ops::get_product::Params::new(7)).await.unwrap();
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 1);
    let event: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(event["operation"], "get_product");
    assert_eq!(event["status"], 404);
}

// ANCHOR: event-field
/// The field `tenant` of the wide event. A key with the name of a built-in field does not compile.
const TENANT: honig::EventKey = honig::EventKey::new("tenant");

/// A layer that adds the tenant of each request to its wide event. A handler does the same with
/// `ctx.event.set(TENANT, tenant)`.
fn with_tenant(mut req: api::Request) -> api::Request {
    let tenant = req.headers().get("x-tenant").and_then(|v| v.to_str().ok()).unwrap_or("none").to_owned();
    if let Some(event) = req.extensions_mut().get_mut::<api::RequestEvent>() {
        event.set(TENANT, tenant);
    }
    req
}
// ANCHOR_END: event-field

#[tokio::test]
async fn a_layer_adds_a_field_to_the_event() {
    let lines = Arc::new(Mutex::new(vec![]));
    let seen = Arc::clone(&lines);
    let service = tower::ServiceBuilder::new()
        .map_response(move |resp: api::Response| {
            seen.lock().unwrap().extend(resp.extensions().get::<api::RequestEvent>().map(api::RequestEvent::to_json));
            resp
        })
        .service(
            api::Server::new(Catalog::default())
                .operation_layer(tower::util::MapRequestLayer::new(with_tenant))
                .into_service(),
        );
    let client = api::Client::new(service).with_api_key("secret");
    client.get_product(ops::get_product::Params::new(7)).await.unwrap();
    let event: serde_json::Value = serde_json::from_str(&lines.lock().unwrap()[0]).unwrap();
    assert_eq!(event["tenant"], "none");
}

// ANCHOR: trace-context
/// Spans exported through OpenTelemetry. The span of a request continues the trace that its `traceparent` names. The
/// requests of the client carry the ones of the current span.
fn exported() -> impl tracing::Subscriber {
    use opentelemetry::trace::TracerProvider as _;
    use tracing_subscriber::layer::SubscriberExt as _;
    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder().build();
    tracing_subscriber::registry().with(tracing_opentelemetry::layer().with_tracer(provider.tracer("shop")))
}
// ANCHOR_END: trace-context

fn trace_id(span: &tracing::Span) -> opentelemetry::trace::TraceId {
    use opentelemetry::trace::TraceContextExt as _;
    use tracing_opentelemetry::OpenTelemetrySpanExt as _;
    span.context().span().span_context().trace_id()
}

#[test]
fn a_request_continues_the_callers_trace() {
    use tracing::Instrument as _;
    // Process-wide and not this thread's: with a thread-local subscriber, a test on another thread that reaches the
    // runtime's request span first can leave it cached as disabled. Only this test inspects spans.
    static EXPORTED: std::sync::Once = std::sync::Once::new();
    EXPORTED.call_once(|| tracing::subscriber::set_global_default(exported()).unwrap());
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let service = api::Server::new(Catalog::default())
        .operation_layer(tower::filter::AsyncFilterLayer::new(move |req: api::Request| {
            if let Ok(mut seen) = record.lock() {
                *seen = Some(trace_id(&tracing::Span::current()));
            }
            std::future::ready(Ok::<_, api::ApiError>(req))
        }))
        .into_service();
    let client = api::Client::new(crate::support::loopback(move |req: api::Request| {
        assert!(req.headers().get("traceparent").and_then(|v| v.to_str().ok()).is_some_and(|p| p.starts_with("00-")));
        // Under a root span of its own as a server on another host is. Only the header links the two.
        service.handle(req).instrument(tracing::info_span!(parent: None, "elsewhere"))
    }))
    .with_api_key("secret");
    let checkout = tracing::info_span!("checkout");
    let sender = trace_id(&checkout);
    honig::block_on(client.get_product(ops::get_product::Params::new(7)).instrument(checkout)).unwrap();
    assert_eq!(*seen.lock().unwrap(), Some(sender));
}

// ANCHOR: axum-fallback
/// An axum router whose undeclared paths reach the server too. They then get its 404 in the error schema and a wide
/// event. Leave the fallback out to give those paths to routes of your own.
fn with_fallback() -> axum::Router {
    let catalog = Arc::new(Catalog::default());
    let server = || api::Server::new(Arc::clone(&catalog));
    server().into_router().fallback_service(server().into_service())
}
// ANCHOR_END: axum-fallback

#[test]
fn an_undeclared_path_under_axum_logs_an_event_through_the_fallback() {
    use tower::ServiceExt as _;
    let req = axum::http::Request::get("/nowhere").body(axum::body::Body::empty()).unwrap();
    let resp = honig::block_on(with_fallback().oneshot(req)).unwrap();
    assert_eq!(resp.status(), 404);
    let event = resp.extensions().get::<api::RequestEvent>().expect("a wide event").to_json();
    let event: serde_json::Value = serde_json::from_str(&event).unwrap();
    assert_eq!((&event["error"], &event["status"]), (&serde_json::json!("not_found"), &serde_json::json!(404)));
}

/// The event records why the request was refused. A layer's 401 is `unauthorized`.
#[tokio::test]
async fn the_event_holds_the_reason_of_a_refusal() {
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let server = api::Server::new(Catalog::default())
        .operation_layer(tower::filter::AsyncFilterLayer::new(|_: api::Request| {
            std::future::ready(Err::<api::Request, _>(api::ApiError::new(StatusCode::UNAUTHORIZED, "expired session")))
        }))
        .into_service();
    let service = tower::ServiceBuilder::new()
        .map_response(move |resp: api::Response| {
            *record.lock().unwrap() = resp.extensions().get::<api::RequestEvent>().cloned();
            resp
        })
        .service(server);
    let client = api::Client::new(service).with_api_key("secret");
    client.get_product(ops::get_product::Params::new(7)).await.unwrap_err();
    let event = seen.lock().unwrap().take().unwrap();
    let error = event.snapshot().error;
    assert!(matches!(&error, Some(api::Reason::Denied(e)) if e.message == "expired session"), "{error:?}");
    assert_eq!(event.fields()["error"], "unauthorized");
}

/// A `TraceLayer` of tower-http reads the wide event from the response: the operation, the route and why the server
/// refused the request.
#[tokio::test]
async fn a_trace_layer_reads_the_event_of_a_refusal() {
    use tower::ServiceExt as _;
    let seen = Arc::new(Mutex::new(vec![]));
    let record = Arc::clone(&seen);
    let trace = tower_http::trace::TraceLayer::new_for_http().on_response(
        move |resp: &axum::response::Response, _: std::time::Duration, _: &tracing::Span| {
            let event = resp.extensions().get::<api::RequestEvent>().map(api::RequestEvent::fields);
            record
                .lock()
                .unwrap()
                .push(event.map(|f| (f["operation"].clone(), f["route"].clone(), f["error"].clone())));
        },
    );
    let server = || api::Server::new(Catalog::default());
    let app = server().into_router().fallback_service(server().into_service()).layer(trace);
    for path in ["/v1/products/7", "/nowhere"] {
        let req = axum::http::Request::get(path).body(axum::body::Body::empty()).unwrap();
        app.clone().oneshot(req).await.unwrap();
    }
    let json = serde_json::Value::from;
    assert_eq!(
        *seen.lock().unwrap(),
        [
            Some((json("get_product"), json("/products/{productId}"), json("unauthorized"))),
            Some((json(""), json(""), json("not_found"))),
        ]
    );
}
