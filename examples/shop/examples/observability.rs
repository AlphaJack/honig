//! Observability: we print one record per request with a field of our own, count the requests by operation and
//! status, and follow one trace from a client to the server.

use honig::ReqwestTransport;
use honig::http::HeaderValue;
use opentelemetry::trace::{TraceId, TracerProvider as _};
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};
use serde_json::{Map, Value};
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
use shop::telemetry::{Metrics, WideEvents};
use std::sync::Mutex;
use std::time::Duration;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

/// A layer that adds the tenant of each request to its record. A handler adds a field with the same line.
fn record_tenant(req: api::OperationRequest<Shop>) -> api::OperationRequest<Shop> {
    let tenant = req.headers().get("x-tenant").and_then(|v| v.to_str().ok()).unwrap_or("none");
    tracing::info!(tenant);
    req
}

/// Prints each span that OpenTelemetry exports, with the number of its trace in the order they appear. A service sends
/// its spans to a collector instead, with the exporter of `opentelemetry-otlp`.
#[derive(Debug, Default)]
struct PrintSpans(Mutex<Vec<TraceId>>);

impl SpanExporter for PrintSpans {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        let mut traces = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for span in batch {
            let id = span.span_context.trace_id();
            let number = traces.iter().position(|trace| *trace == id).unwrap_or_else(|| {
                traces.push(id);
                traces.len() - 1
            });
            println!("span:     {} in trace {}", span.name, number + 1);
        }
        Ok(())
    }
}

/// Prints every record, counts every request in `metrics` and exports every span. A service keeps every failed or slow
/// request and a sample of the others: `WideEvents::new(write, Duration::from_millis(100), 10)`.
fn telemetry(metrics: Metrics) -> impl tracing::Subscriber {
    // A record has a dozen fields: this program prints the request, its status and our own field `tenant`.
    let records = WideEvents::new(
        |line| {
            let record: Map<String, Value> = serde_json::from_str(&line).unwrap_or_default();
            let field = |name: &str| match record.get(name) {
                Some(Value::String(text)) => text.clone(),
                other => other.map_or_else(String::new, Value::to_string),
            };
            let (request, status, tenant) = (field("otel.name"), field("http.response.status_code"), field("tenant"));
            println!("record:   {request} answered {status}, tenant {tenant}, {} fields", record.len());
        },
        Duration::from_millis(100),
        1,
    );
    let provider = SdkTracerProvider::builder().with_simple_exporter(PrintSpans::default()).build();
    let spans = tracing_opentelemetry::layer().with_tracer(provider.tracer("shop"));
    tracing_subscriber::registry().with(records).with(metrics).with(spans)
}

/// Creates a jar and asks for one that does not exist: two requests of one trace.
async fn checkout(client: &api::Client) -> Result<(), api::ClientError> {
    let jar = types::JarRequest::new("Acacia honey");
    let created = client.create_product(ops::create_product::Params::new(jar.into())).await?.into_result()?;
    client.get_product(ops::get_product::Params::new(created.id() + 1)).await?.into_result().ok();
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let metrics = Metrics::default();
    tracing::subscriber::set_global_default(telemetry(metrics.clone()))?;

    let shop = api::Server::new(Shop::default())
        .operation_layer(tower::util::MapRequestLayer::new(record_tenant))
        .into_service();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(axum::serve(listener, axum::Router::new().fallback_service(shop)).into_future());

    // The client of another service, which names its tenant in a header of each request.
    let transport = tower::ServiceBuilder::new()
        .layer(tower::util::MapRequestLayer::new(|mut req: api::Request| {
            req.headers_mut().insert("x-tenant", HeaderValue::from_static("acme"));
            req
        }))
        .service(ReqwestTransport::new());
    let client = api::Client::new(base_url, transport)?.with_bearer(shop::TOKEN);

    // The server runs in a task of its own, so its spans have no parent there. The `traceparent` header of each request
    // carries the trace of `checkout` to it.
    checkout(&client).instrument(tracing::info_span!("checkout")).await?;

    for count in metrics.render().lines().filter(|line| line.contains("_count")) {
        println!("metric:   {count}");
    }
    Ok(())
}
