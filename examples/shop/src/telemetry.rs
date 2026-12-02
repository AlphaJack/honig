//! One record per request, built from the span that Honig opens for it: the wide event.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

// ANCHOR: wide-events
/// A `tracing` layer that writes one JSON record per request when the span of the request closes. The record has the
/// fields of the span and of every event inside it, such as `tracing::info!(tenant = %tenant)` in a handler.
///
/// It keeps every failed or slow request and one in `sample` of the others.
pub struct WideEvents<W> {
    write: W,
    slow: Duration,
    sample: u64,
    seen: AtomicU64,
}

impl<W: Fn(String) + Send + Sync + 'static> WideEvents<W> {
    /// Writes each kept record with `write`. Keeps every request slower than `slow` and one in `sample` of the others.
    pub const fn new(write: W, slow: Duration, sample: u64) -> Self {
        Self { write, slow, sample, seen: AtomicU64::new(0) }
    }

    /// Whether to write the record of a request that took `took`.
    fn keep(&self, record: &Map<String, Value>, took: Duration) -> bool {
        let failed = record.contains_key("error.type")
            || record.get("http.response.status_code").and_then(Value::as_u64).is_some_and(|status| status >= 500);
        failed || took >= self.slow || self.seen.fetch_add(1, Ordering::Relaxed).is_multiple_of(self.sample.max(1))
    }
}

/// The record of one request so far, in the extensions of its span.
struct WideEvent {
    fields: Map<String, Value>,
    started: Instant,
}

impl Visit for WideEvent {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields.insert(field.name().to_owned(), value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.fields.insert(field.name().to_owned(), value.into());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.fields.insert(field.name().to_owned(), value.into());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.fields.insert(field.name().to_owned(), value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.fields.insert(field.name().to_owned(), format!("{value:?}").into());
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
        let took = event.started.elapsed();
        let mut fields = event.fields;
        fields.insert("duration_us".to_owned(), u64::try_from(took.as_micros()).unwrap_or(u64::MAX).into());
        if self.keep(&fields, took) {
            (self.write)(Value::Object(fields).to_string());
        }
    }
}
// ANCHOR_END: wide-events
