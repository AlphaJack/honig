//! The latency bench of streamed responses: the time from a handler sending an event to the client receiving it, over
//! HTTP on loopback, for SSE and JSON Lines. One event is in flight at a time, so the time is that of one event alone
//! and not of a queue. The generated server and client race a hand-rolled axum server read by plain `reqwest`. It
//! needs a release build: `cargo bench -p cost --bench latency`.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::response::IntoResponse;
use axum::response::sse::{Event, Sse};
use cost::v32_sse_items::api::{self, operations as ops, types, types::HiveEvent};
use futures_util::{Stream, StreamExt};
use honig::ReqwestTransport;
use honig::http::header;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Events timed per side and framing.
const EVENTS: usize = 2_000;
/// Events sent first and not timed: the connection and the caches warm up.
const WARMUP: usize = 200;

/// The hive whose updates the bench sends and the client follows.
const HIVE: &str = "north";

/// The events that the handler sends, from the bench.
type Feed = Arc<Mutex<Option<UnboundedReceiver<HiveEvent>>>>;

/// The events of `feed` for hive `name` as they come. The first request takes them.
fn events(feed: &Feed, name: String) -> impl Stream<Item = HiveEvent> + Send + 'static {
    let rx = feed.lock().ok().and_then(|mut f| f.take());
    let all = futures_util::stream::unfold(rx, |rx| async move {
        let mut rx = rx?;
        rx.recv().await.map(|e| (e, Some(rx)))
    });
    all.filter(move |e| std::future::ready(e.hive == name))
}

/// Answers the two streamed operations with the events of the bench.
struct Hives(Feed);

impl api::Api for Hives {
    async fn hive_stream(&self, req: ops::hive_stream::Request) -> Result<ops::hive_stream::Response, api::ApiError> {
        Ok(ops::hive_stream::Response::Ok(api::Items::stream(events(&self.0, req.params.hive))))
    }
    async fn hive_changes(
        &self,
        req: ops::hive_changes::Request,
    ) -> Result<ops::hive_changes::Response, api::ApiError> {
        let changes = events(&self.0, req.params.hive).map(types::HiveChange::from);
        Ok(ops::hive_changes::Response::Ok(api::Items::stream(changes)))
    }
    async fn hive_lines(&self, req: ops::hive_lines::Request) -> Result<ops::hive_lines::Response, api::ApiError> {
        Ok(ops::hive_lines::Response::Ok(api::Items::stream(events(&self.0, req.params.hive))))
    }
    async fn hive_updates(
        &self,
        req: ops::hive_updates::Request,
    ) -> Result<ops::hive_updates::Response, api::ApiError> {
        let hive = req.params.hive;
        let data = std::collections::BTreeMap::from([("hive".to_owned(), serde_json::Value::from(hive.as_str()))]);
        let update = types::builders::HiveUpdatesOkItem {}.id(hive).data(data).build();
        Ok(ops::hive_updates::Response::Ok(api::Items::from(vec![update])))
    }
    async fn support_stream(
        &self,
        req: ops::support_stream::Request,
    ) -> Result<ops::support_stream::Response, api::ApiError> {
        let event = [("ticket".to_owned(), serde_json::Value::from(req.params.ticket))].into();
        Ok(ops::support_stream::Response::Ok(api::Items::from(vec![event])))
    }
    async fn hive_batch(&self, mut req: ops::hive_batch::Request) -> Result<ops::hive_batch::Response, api::ApiError> {
        while let Some(hive) = req.params.body.next().await {
            std::hint::black_box(hive?);
        }
        Ok(ops::hive_batch::Response::NoContent)
    }
    async fn hive_top(&self, req: ops::hive_top::Request) -> Result<ops::hive_top::Response, api::ApiError> {
        let top = (0..req.params.limit.get()).map(|jars| HiveEvent::new(HIVE, jars));
        Ok(ops::hive_top::Response::Ok(api::Items::from(top.collect::<Vec<_>>())))
    }
}

/// The hand-rolled server: the same paths, each event written as the framing needs it.
fn baseline(feed: Feed) -> axum::Router {
    let sse_feed = Arc::clone(&feed);
    axum::Router::new()
        .route(
            "/hives/{hive}/stream",
            axum::routing::get(move |axum::extract::Path(hive): axum::extract::Path<String>| {
                let events = events(&sse_feed, hive).map(|h| Ok::<_, Infallible>(Event::default().data(json(&h))));
                std::future::ready(Sse::new(events).into_response())
            }),
        )
        .route(
            "/hives/{hive}/lines",
            axum::routing::get(move |axum::extract::Path(hive): axum::extract::Path<String>| {
                let lines = events(&feed, hive).map(|h| Ok::<_, Infallible>(format!("{}\n", json(&h))));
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
            Self::Sse => "/hives/north/stream",
            Self::Lines => "/hives/north/lines",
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
        send.send(HiveEvent::new(HIVE, jars)).expect("the handler listens");
        let received = next().await;
        let elapsed = started.elapsed();
        assert_eq!(received.jars, jars, "the events arrive in order");
        if i >= WARMUP {
            out.push(elapsed);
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
        Framing::Sse => match client.hive_stream(HIVE.to_owned()).await {
            Ok(api::Streamed::Stream(items)) => items,
            other => panic!("the SSE stream: {other:?}"),
        },
        Framing::Lines => match client.hive_lines(HIVE.to_owned()).await {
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
