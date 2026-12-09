//! The latency bench of streamed responses: the time from a handler sending an event to the client receiving it, over
//! HTTP on loopback, for SSE and JSON Lines. One event is in flight at a time, so the time is that of one event alone
//! and not of a queue. The generated server and client race a hand-rolled axum server read by plain `reqwest`. It
//! needs a release build: `cargo bench -p e2e --bench latency`.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::response::IntoResponse;
use axum::response::sse::{Event, Sse};
use e2e::v32_sse_items::api::{self, Problem, operations as ops, types::HiveEvent};
use futures_util::{Stream, StreamExt};
use honig::ReqwestTransport;
use honig::http::{StatusCode, header};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Events timed per side and framing.
const EVENTS: usize = 2_000;
/// Events sent first and not timed: the connection and the caches warm up.
const WARMUP: usize = 200;

/// The events that the handler sends, from the bench.
type Feed = Arc<Mutex<Option<UnboundedReceiver<HiveEvent>>>>;

/// The events of `feed` as they come. The first request takes them.
fn events(feed: &Feed) -> impl Stream<Item = HiveEvent> + Send + 'static {
    let rx = feed.lock().ok().and_then(|mut f| f.take());
    futures_util::stream::unfold(rx, |rx| async move {
        let mut rx = rx?;
        rx.recv().await.map(|e| (e, Some(rx)))
    })
}

/// Answers the two streamed operations with the events of the bench.
struct Hives(Feed);

/// The answer of an operation that the bench does not call.
fn unused() -> api::ApiError {
    api::ApiError::from(Problem::new(StatusCode::NOT_IMPLEMENTED, "not benched"))
}

impl api::Api for Hives {
    async fn hive_stream(
        &self,
        _: ops::hive_stream::HandlerRequest,
    ) -> Result<ops::hive_stream::Response, api::ApiError> {
        Ok(ops::hive_stream::Response::Ok(api::Items::stream(events(&self.0))))
    }
    async fn hive_lines(&self, _: ops::hive_lines::HandlerRequest) -> Result<ops::hive_lines::Response, api::ApiError> {
        Ok(ops::hive_lines::Response::Ok(api::Items::stream(events(&self.0))))
    }
    async fn hive_updates(
        &self,
        _: ops::hive_updates::HandlerRequest,
    ) -> Result<ops::hive_updates::Response, api::ApiError> {
        Err(unused())
    }
    async fn support_stream(
        &self,
        _: ops::support_stream::HandlerRequest,
    ) -> Result<ops::support_stream::Response, api::ApiError> {
        Err(unused())
    }
    async fn hive_batch(&self, _: ops::hive_batch::HandlerRequest) -> Result<ops::hive_batch::Response, api::ApiError> {
        Err(unused())
    }
    async fn hive_top(&self, _: ops::hive_top::HandlerRequest) -> Result<ops::hive_top::Response, api::ApiError> {
        Err(unused())
    }
}

/// The hand-rolled server: the same paths, each event written as the framing needs it.
fn baseline(feed: Feed) -> axum::Router {
    let sse_feed = Arc::clone(&feed);
    axum::Router::new()
        .route(
            "/hives/stream",
            axum::routing::get(move || {
                let events = events(&sse_feed).map(|h| Ok::<_, Infallible>(Event::default().data(json(&h))));
                std::future::ready(Sse::new(events).into_response())
            }),
        )
        .route(
            "/hives/lines",
            axum::routing::get(move || {
                let lines = events(&feed).map(|h| Ok::<_, Infallible>(format!("{}\n", json(&h))));
                let body = axum::body::Body::from_stream(lines);
                std::future::ready(([(header::CONTENT_TYPE, "application/jsonl")], body).into_response())
            }),
        )
}

/// Returns the JSON of a hive.
fn json(h: &HiveEvent) -> String {
    serde_json::to_string(h).unwrap_or_default()
}

/// Serves `router` on loopback and returns its base URL.
async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
    let base_url = format!("http://{}", listener.local_addr().expect("its address"));
    tokio::spawn(async move { axum::serve(listener, router).await });
    base_url
}

/// The framings of a streamed response.
#[derive(Clone, Copy)]
enum Framing {
    Sse,
    Lines,
}

impl Framing {
    const fn name(self) -> &'static str {
        match self {
            Self::Sse => "sse",
            Self::Lines => "jsonl",
        }
    }

    const fn path(self) -> &'static str {
        match self {
            Self::Sse => "/hives/stream",
            Self::Lines => "/hives/lines",
        }
    }

    /// The bytes that end one event.
    const fn end(self) -> &'static [u8] {
        match self {
            Self::Sse => b"\n\n",
            Self::Lines => b"\n",
        }
    }
}

/// Returns the time each event took from `send` to the client receiving it through `next`.
async fn times(send: &UnboundedSender<HiveEvent>, mut next: impl AsyncFnMut() -> HiveEvent) -> Vec<Duration> {
    let mut out = Vec::with_capacity(EVENTS);
    for i in 0..WARMUP + EVENTS {
        let jars = i64::try_from(i).unwrap_or_default();
        let started = Instant::now();
        send.send(HiveEvent { hive: format!("h{i}"), jars }).expect("the handler listens");
        let received = next().await;
        let took = started.elapsed();
        assert_eq!(received.jars, jars, "the events arrive in order");
        if i >= WARMUP {
            out.push(took);
        }
    }
    out
}

/// The times of the generated server and client.
async fn generated(framing: Framing) -> Vec<Duration> {
    let (send, receive) = unbounded_channel();
    let server = api::Server::new(Hives(Arc::new(Mutex::new(Some(receive)))));
    let router = axum::Router::new().fallback_service(server.into_service());
    let client = api::Client::new(serve(router).await, ReqwestTransport::new()).expect("a client");
    let mut items = match framing {
        Framing::Sse => match client.hive_stream().await {
            Ok(api::Streamed::Stream(items)) => items,
            other => panic!("the SSE stream: {other:?}"),
        },
        Framing::Lines => match client.hive_lines().await {
            Ok(api::Streamed::Stream(items)) => items,
            other => panic!("the JSON Lines stream: {other:?}"),
        },
    };
    times(&send, async || items.next().await.expect("an event").expect("a hive")).await
}

/// The times of the hand-rolled server and a `reqwest` client that splits the body itself.
async fn hand_rolled(framing: Framing) -> Vec<Duration> {
    let (send, receive) = unbounded_channel();
    let base_url = serve(baseline(Arc::new(Mutex::new(Some(receive))))).await;
    let mut response =
        reqwest::Client::new().get(format!("{base_url}{}", framing.path())).send().await.expect("the stream");
    let mut buf: Vec<u8> = vec![];
    times(&send, async || {
        loop {
            if let Some(at) = buf.windows(framing.end().len()).position(|w| w == framing.end()) {
                let event: Vec<u8> = buf.drain(..at + framing.end().len()).collect();
                let text = String::from_utf8_lossy(&event);
                let json = match framing {
                    Framing::Sse => text.trim_end().strip_prefix("data:").unwrap_or_default().trim_start(),
                    Framing::Lines => text.trim_end(),
                };
                break serde_json::from_str(json).expect("a hive");
            }
            let chunk = response.chunk().await.expect("the body").expect("more of it");
            buf.extend_from_slice(&chunk);
        }
    })
    .await
}

/// The time at `percent` of the sorted `times`, in microseconds.
fn at(times: &[Duration], percent: usize) -> f64 {
    let i = times.len().saturating_sub(1) * percent / 100;
    times.get(i).map_or(0.0, |d| d.as_secs_f64() * 1e6)
}

fn main() {
    let runtime = cost::runtime();
    println!("{:<6} {:>9} {:>9} {:>9} {:>9} {:>6}", "kind", "head_p50", "base_p50", "head_p99", "base_p99", "ratio");
    for framing in [Framing::Sse, Framing::Lines] {
        let mut head = runtime.block_on(generated(framing));
        let mut base = runtime.block_on(hand_rolled(framing));
        head.sort_unstable();
        base.sort_unstable();
        let (head_p50, base_p50) = (at(&head, 50), at(&base, 50));
        println!(
            "{:<6} {head_p50:>9.1} {base_p50:>9.1} {:>9.1} {:>9.1} {:>6.2}",
            framing.name(),
            at(&head, 99),
            at(&base, 99),
            head_p50 / base_p50
        );
    }
}
