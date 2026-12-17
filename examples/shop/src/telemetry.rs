//! One record per request, built from the span that Honig opens for it: the wide event.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

/// A `tracing` layer that writes one JSON record per request when the span of the request closes.
///
/// The record has the fields of the span and of every event inside it, such as `tracing::info!(tenant = %tenant)` in a
/// handler.
///
/// It keeps every failed or slow request and one in `sample` of the others.
pub struct WideEvents<W> {
    write: W,
    slow: Duration,
    sample: u64,
    seen: AtomicU64,
}

impl<W> std::fmt::Debug for WideEvents<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WideEvents").field("slow", &self.slow).field("sample", &self.sample).finish_non_exhaustive()
    }
}

impl<W: Fn(String) + Send + Sync + 'static> WideEvents<W> {
    /// Writes each kept record with `write`. Keeps every request slower than `slow` and one in `sample` of the others.
    pub const fn new(write: W, slow: Duration, sample: u64) -> Self {
        Self { write, slow, sample, seen: AtomicU64::new(0) }
    }

    /// Whether to write the record of a request that took `elapsed`.
    fn keep(&self, record: &Map<String, Value>, elapsed: Duration) -> bool {
        let failed = record.contains_key("error.type")
            || record.get("http.response.status_code").and_then(Value::as_u64).is_some_and(|status| status >= 500);
        failed || elapsed >= self.slow || self.seen.fetch_add(1, Ordering::Relaxed).is_multiple_of(self.sample.max(1))
    }
}

/// The record of one request so far, in the extensions of its span.
struct WideEvent {
    fields: Map<String, Value>,
    started: Instant,
}

impl WideEvent {
    /// Adds a field to the record. The `otel.` fields tell an OpenTelemetry exporter how to name the span, and repeat
    /// the method and the route.
    fn insert(&mut self, field: &Field, value: Value) {
        if !field.name().starts_with("otel.") {
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for WideEvent {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.insert(field, value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.insert(field, value.into());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.insert(field, value.into());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.insert(field, value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}").into());
    }
}

impl<S, W> tracing_subscriber::Layer<S> for WideEvents<W>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: Fn(String) + Send + Sync + 'static,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id).filter(|_| attrs.metadata().name() == "request") else { return };
        let mut event = WideEvent { fields: Map::new(), started: Instant::now() };
        attrs.record(&mut event);
        span.extensions_mut().insert(event);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        if let Some(event) = span.extensions_mut().get_mut::<WideEvent>() {
            values.record(event);
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        let Some(scope) = ctx.event_scope(event) else { return };
        for span in scope {
            if let Some(record) = span.extensions_mut().get_mut::<WideEvent>() {
                event.record(record);
                record.fields.remove("message");
                return;
            }
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(event) = ctx.span(&id).and_then(|span| span.extensions_mut().remove::<WideEvent>()) else { return };
        let elapsed = event.started.elapsed();
        let mut fields = event.fields;
        fields.insert("duration_us".to_owned(), u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX).into());
        if self.keep(&fields, elapsed) {
            (self.write)(Value::Object(fields).to_string());
        }
    }
}

/// The upper bounds of the duration buckets in seconds: the ones that OpenTelemetry advises for
/// `http.server.request.duration`.
const BUCKETS: [f64; 14] = [0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0];

/// The requests of one operation that ended with one status.
#[derive(Debug, Default)]
struct Histogram {
    /// How many requests took at most each bound of [`BUCKETS`].
    buckets: [u64; BUCKETS.len()],
    count: u64,
    seconds: f64,
}

/// A `tracing` layer that counts each request and its duration by operation and status when the span of the request
/// closes. Clones share the counts, so one goes into the subscriber and one serves them.
#[derive(Debug, Clone, Default)]
pub struct Metrics(std::sync::Arc<std::sync::Mutex<BTreeMap<(String, u64), Histogram>>>);

impl Metrics {
    /// Returns the histogram `http_server_request_duration_seconds` in the Prometheus text format.
    pub fn render(&self) -> String {
        const NAME: &str = "http_server_request_duration_seconds";
        let mut out = format!("# TYPE {NAME} histogram\n");
        for ((operation, status), h) in self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter() {
            let labels = format!("operation=\"{operation}\",http_response_status_code=\"{status}\"");
            for (le, count) in BUCKETS.iter().zip(h.buckets) {
                out += &format!("{NAME}_bucket{{{labels},le=\"{le}\"}} {count}\n");
            }
            out += &format!("{NAME}_bucket{{{labels},le=\"+Inf\"}} {}\n", h.count);
            out += &format!("{NAME}_sum{{{labels}}} {}\n{NAME}_count{{{labels}}} {}\n", h.seconds, h.count);
        }
        out
    }
}

/// The operation and the status of one request so far, in the extensions of its span.
struct Measured {
    operation: String,
    status: u64,
    started: Instant,
}

impl Visit for Measured {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "operation" {
            value.clone_into(&mut self.operation);
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "http.response.status_code" {
            self.status = value;
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::Layer<S> for Metrics {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id).filter(|_| attrs.metadata().name() == "request") else { return };
        let mut measured = Measured { operation: String::new(), status: 0, started: Instant::now() };
        attrs.record(&mut measured);
        span.extensions_mut().insert(measured);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        if let Some(measured) = span.extensions_mut().get_mut::<Measured>() {
            values.record(measured);
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(m) = ctx.span(&id).and_then(|span| span.extensions_mut().remove::<Measured>()) else { return };
        let seconds = m.started.elapsed().as_secs_f64();
        let mut all = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let h = all.entry((m.operation, m.status)).or_default();
        for (bound, count) in BUCKETS.iter().zip(&mut h.buckets) {
            *count += u64::from(seconds <= *bound);
        }
        h.count += 1;
        h.seconds += seconds;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tracing_subscriber::layer::SubscriberExt as _;

    use super::WideEvents;

    /// The record keeps the facts of the request and leaves out the `otel.` fields, which repeat them.
    #[test]
    fn a_record_has_no_otel_field() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&written);
        let write = move |line: String| sink.lock().unwrap().push(line);
        let subscriber = tracing_subscriber::registry().with(WideEvents::new(write, Duration::ZERO, 1));
        tracing::subscriber::with_default(subscriber, || {
            drop(tracing::info_span!("request", "otel.name" = "GET /products", "http.route" = "/products"));
        });
        let record: serde_json::Value = serde_json::from_str(&written.lock().unwrap()[0]).unwrap();
        assert_eq!(record.get("otel.name"), None);
        assert_eq!(record["http.route"], "/products");
    }
}
