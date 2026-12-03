//! The wide event of each request that a test sends: the record that `shop::telemetry::WideEvents` writes when the
//! span of the request closes.

use std::cell::RefCell;
use std::time::Duration;

use shop::telemetry::WideEvents;

thread_local! {
    /// The records of the spans that closed on this thread.
    static WRITTEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Returns what `run` resolves to and the record of each request whose span closed on this thread meanwhile. A
/// single-thread runtime, the default of `#[tokio::test]`, closes every span of `run` on this thread.
///
/// The subscriber is process-wide and not this thread's: with a thread-local one, a test on another thread that
/// reaches the request span first can leave it cached as disabled. It also exports spans through OpenTelemetry, so a
/// request continues the trace of its `traceparent`.
pub async fn recorded<T>(run: impl Future<Output = T>) -> (T, Vec<serde_json::Value>) {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        use opentelemetry::trace::TracerProvider as _;
        use tracing_subscriber::layer::SubscriberExt as _;
        let write = |line: String| WRITTEN.with(|written| written.borrow_mut().push(line));
        let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder().build();
        let subscriber = tracing_subscriber::registry()
            .with(WideEvents::new(write, Duration::MAX, 1))
            .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("shop")));
        tracing::subscriber::set_global_default(subscriber).unwrap();
    });
    WRITTEN.with(|written| written.borrow_mut().clear());
    let out = run.await;
    let records = WRITTEN.with(RefCell::take).iter().map(|line| serde_json::from_str(line).unwrap()).collect();
    (out, records)
}
