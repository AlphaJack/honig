//! The cost of a request, in one place: each kind of path as a generated server and a hand-rolled axum baseline, the
//! request of each size, how one request is served, timed and counted, and the budget of each kind. Both serve in the
//! process through `oneshot`, so no socket or other process adds noise.
//!
//! - `tests/e2e/tests/allocations.rs`: no kind allocates more than `max_allocs` times its baseline at each of
//!   [`BENCH_SIZES`].
//! - `benches/time.rs`: no kind needs more than `max_time` times its baseline in a release build at three of
//!   them, nor much more at one.
//! - `roundtrip.rs` with `tests/e2e/tests/allocations.rs`: the same from the generated client through the generated
//!   server and back, against a hand-rolled client and server.
//! - `roundtrip.rs` with `benches/roundtrip.rs`: the time of the generated client against a hand-rolled one,
//!   both sending to the hand-rolled server.
//! - `connection.rs` with `benches/scaling.rs`: the instructions of a request over a connection.
//! - `benches/memory.rs`: no kind keeps more peak heap than its limit at 1 MiB and 32 MiB.

use std::convert::Infallible;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::http::{Request, Version, header};
use bench_support::Work;
use bench_support::counting;
use bench_support::results::Results;
use bench_support::table::{self, Column, Table};
use http_body_util::BodyExt;
use tower::{Service, ServiceExt};

mod connection;
pub mod payload;
pub mod roundtrip;
pub mod servers;
pub mod websocket;

// The generated code that is measured, compiled from the files of `tests/e2e`: a bench then builds these fixtures and
// not every one.
/// Generated from `tests/fixtures/asyncapi/live-orders.yaml`.
#[path = "../../e2e/src/asyncapi_live_orders"]
pub mod asyncapi_live_orders {
    pub mod api;
}
/// Generated from `tests/fixtures/v32/download.yaml`.
#[path = "../../e2e/src/v32_download"]
pub mod v32_download {
    pub mod api;
}
/// Generated from `tests/fixtures/v32/multipart.yaml`.
#[path = "../../e2e/src/v32_multipart"]
pub mod v32_multipart {
    pub mod api;
}
/// Generated from `tests/fixtures/v32/sse-items.yaml`.
#[path = "../../e2e/src/v32_sse_items"]
pub mod v32_sse_items {
    pub mod api;
}
/// Generated from `tests/fixtures/v32/uploads.yaml`.
#[path = "../../e2e/src/v32_uploads"]
pub mod v32_uploads {
    pub mod api;
}
/// Generated from `tests/fixtures/v32/validation.yaml`.
#[path = "../../e2e/src/v32_validation"]
pub mod v32_validation {
    pub mod api;
}
/// Generated from `tests/fixtures/v32/xml.yaml`.
#[path = "../../e2e/src/v32_xml"]
pub mod v32_xml {
    pub mod api;
}

use payload::{
    BATCH_TYPE, FRAME, SCAN_TYPE, address_body, batch_body, claim_body, document_body, manifest_body, member_body,
    order_body, order_form, quote_form, return_body, scan_body, shipment_body, size, upload_body,
};
use servers::SECTIONS;

/// A service that answers a request in the process: an axum router, or a generated server alone.
pub trait Serves:
    Service<Request<Body>, Response = axum::http::Response<Self::Body>, Error = Infallible, Future: Send> + Clone
{
    /// The body of its response.
    type Body: HttpBody<Data = Bytes> + Unpin;
}

impl<S, B> Serves for S
where
    S: Service<Request<Body>, Response = axum::http::Response<B>, Error = Infallible, Future: Send> + Clone,
    B: HttpBody<Data = Bytes> + Unpin,
{
    type Body = B;
}

/// The sizes that both benches check every kind at. A kind keeps one budget across them.
pub const BENCH_SIZES: [usize; 4] = [256, 2 << 10, 16 << 10, 1 << 20];

/// The table that a bench prints, per kind of path and size.
///
/// It shows what the generated side (`head`), its baseline (`base`) and, with `main`, the generated side on `main`
/// measured, as wide as `sample`, the ratio of the first two, the budget of the kind and whether it passes.
pub fn bench_table(head: &'static str, base: &'static str, main: Option<&'static str>, sample: &str) -> Table {
    let sizes = BENCH_SIZES.map(table::kib);
    let widest_size = sizes.iter().max_by_key(|s| s.len()).map_or("", String::as_str);
    let widest_path = paths(BENCH_SIZES[0]).iter().map(|p| p.name.len()).max().unwrap_or_default();
    let main = main.map(|m| Column::right(m, sample));
    let columns = [Column::left("request", widest_path), Column::right("size_KiB", widest_size)]
        .into_iter()
        .chain([Column::right(head, sample), Column::right(base, sample)])
        .chain(main)
        .chain([Column::right("ratio", "99.99"), Column::right("max", "9.99"), Column::left("result", "FAIL".len())]);
    Table::new(&columns.collect::<Vec<_>>())
}

/// One row of a bench: a kind of path at a size, both sides as measured, their ratio and the budget of the kind.
#[derive(Debug)]
pub struct Measured {
    /// The name of the kind of path.
    pub path: &'static str,
    /// The payload in bytes.
    pub size: usize,
    /// What the generated side and its baseline measured.
    pub sides: [f64; 2],
    /// The generated side over its baseline.
    pub ratio: f64,
    /// The budget of the ratio.
    pub max: f64,
}

/// Prints the table of a timing bench, saves its results under `name`, then every failure. Fails when any row or
/// side did.
pub fn finish(
    name: &str,
    table: &Table,
    rows: Vec<Measured>,
    mut failed: Vec<String>,
    started: Instant,
) -> std::process::ExitCode {
    let mut results = Results::open(name);
    failed.extend(print_rows(table, 1, rows, Some(&mut results)));
    results.save();
    // stdout, after the table: on stderr a line lands inside it.
    println!("ran {:.1}s", started.elapsed().as_secs_f64());
    for f in &failed {
        println!("FAIL {f}");
    }
    if failed.is_empty() { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}

/// Sizes of one kind that may be over their budget at once: the noise of the runner puts one or two over, a change to
/// the kind more.
const TOLERATED: usize = 2;
/// How far one size may go over its budget before it fails alone.
const MARGIN: f64 = 0.10;

/// Whether each of `rows` fails: it is over its budget, and so are more than [`TOLERATED`] sizes of its kind, or it is
/// over by more than [`MARGIN`].
fn failing(rows: &[Measured]) -> Vec<bool> {
    let over = |r: &Measured| r.ratio > r.max;
    rows.iter()
        .map(|row| {
            let kind = rows.iter().filter(|r| r.path == row.path && over(r)).count();
            over(row) && (kind > TOLERATED || row.ratio > row.max + MARGIN)
        })
        .collect()
}

/// Prints `rows` by path and then by size, each side with `decimals`.
///
/// The sizes of one kind sit together, with an empty line between kinds.
/// With `results`, the generated side stands beside the one that `main` measured, and is kept there for the next run on
/// `main`.
/// Returns each row that fails: it is over its budget, and so are more than two sizes of its kind, or it is over by more
/// than 0.10. A row over its budget that does not fail shows `over`.
pub fn print_rows(
    table: &Table,
    decimals: usize,
    mut rows: Vec<Measured>,
    mut results: Option<&mut Results>,
) -> Vec<String> {
    rows.sort_by_key(|r| (r.path, r.size));
    let fails = failing(&rows);
    let mut over = vec![];
    let mut last = None;
    for (Measured { path, size, sides: [head, base], ratio, max }, failed) in rows.into_iter().zip(fails) {
        if last.is_some_and(|l| l != path) {
            println!();
        }
        last = Some(path);
        let result = if failed {
            "FAIL"
        } else if ratio > max {
            "over"
        } else {
            "ok"
        };
        let key = format!("{path}/{size}/head");
        let main = results.as_deref_mut().map(|r| {
            r.record(&key, head);
            bench_support::results::shown(r.main(&key), decimals)
        });
        let mut cells =
            vec![path.to_owned(), table::kib(size), format!("{head:.decimals$}"), format!("{base:.decimals$}")];
        cells.extend(main);
        cells.extend([format!("{ratio:.2}"), format!("{max:.2}"), result.to_owned()]);
        table.row(&cells);
        if failed {
            over.push(format!("{path} at {}", table::size(size)));
        }
    }
    over
}

/// One kind of path, the request that it gets at one size, and its budgets against its baseline.
///
/// The allocation budget at each of [`BENCH_SIZES`] is the ratio of the kind at that size, the higher of Linux and
/// macOS, rounded up to the next 0.05: counts are the same on every run of one OS, so it needs no other margin. The
/// last one also holds at the larger sizes of `benches/memory.rs`. The time budget at each of [`BENCH_SIZES`] is the
/// worst ratio of the kind at that size in the CI runs so far and a tenth more, rounded up to the next 0.05: ratios
/// differ between machines, so they come from the runner that enforces them. Lower a budget when a change makes the
/// kind cheaper.
#[derive(Debug)]
pub struct Path {
    /// The kind of path, as the tables show it.
    pub name: &'static str,
    method: &'static str,
    uri: &'static str,
    content_type: &'static str,
    accept: &'static str,
    body: Bytes,
    /// At most how many times the allocations of the baseline, at each of [`BENCH_SIZES`].
    pub max_allocs: [f64; BENCH_SIZES.len()],
    /// At most how many times the time of the baseline in a release build, at each of [`BENCH_SIZES`]: the worst ratio
    /// on the CI runner plus 0.05, rounded up to the next 0.05. A run fails only as [`print_rows`] says.
    pub max_time: [f64; BENCH_SIZES.len()],
    /// At most how many times the peak heap of the baseline in `benches/memory.rs`, when its body is buffered whole.
    pub max_peak: f64,
    /// Its body streams, so it keeps about the same heap at any size.
    pub streamed: bool,
    /// Its request fails a check, so both sides refuse it with the same problem.
    pub refused: bool,
}

/// How many times its baseline's peak heap a kind buffered whole may keep, unless its `max_peak` says otherwise.
pub const WHOLE_PEAK: f64 = 1.05;

/// Returns the budget of `budgets` at `size`: that of the largest of [`BENCH_SIZES`] up to it, else of the smallest.
#[must_use]
pub fn allocs_at(budgets: &[f64; BENCH_SIZES.len()], size: usize) -> f64 {
    budgets[BENCH_SIZES.iter().rposition(|&s| s <= size).unwrap_or(0)]
}

/// Every kind of path at `size`. Set [`SIZE`](payload::SIZE) to it before the routers serve.
pub fn paths(size: usize) -> Vec<Path> {
    let path = |name, method, uri, accept, (max_allocs, max_time)| Path {
        name,
        method,
        uri,
        content_type: "",
        accept,
        body: Bytes::new(),
        max_allocs,
        max_time,
        max_peak: WHOLE_PEAK,
        streamed: false,
        refused: false,
    };
    let streamed = |name, uri, accept, budgets| Path { streamed: true, ..path(name, "GET", uri, accept, budgets) };
    vec![
        Path {
            content_type: "application/octet-stream",
            body: upload_body(size),
            streamed: true,
            ..path("upload", "PUT", "/up/files/a", "*/*", ([0.73, 0.73, 0.73, 0.73], [1.6, 1.65, 1.65, 1.8]))
        },
        Path {
            content_type: BATCH_TYPE,
            body: batch_body(size),
            // The parts and the items they decode into are held at once: the baseline decodes each part as it reads it.
            max_peak: 2.7,
            ..path("multipart_mixed", "POST", "/mp/batches", "*/*", ([1.05, 1.45, 1.9, 2.0], [1.9, 1.9, 1.85, 1.85]))
        },
        Path {
            content_type: SCAN_TYPE,
            body: scan_body(size),
            ..path("multipart_b64", "POST", "/mp/scans", "*/*", ([0.7, 0.7, 0.7, 0.75], [1.4, 1.4, 1.45, 1.25]))
        },
        Path {
            content_type: SCAN_TYPE,
            body: order_form(size),
            // A value per part: the baseline streams each part and keeps two lists.
            max_peak: 2.8,
            ..path("multipart_fields", "POST", "/mp/orders", "*/*", ([0.45, 0.2, 0.1, 0.05], [0.95, 0.6, 0.45, 0.45]))
        },
        Path {
            content_type: SCAN_TYPE,
            body: quote_form(size),
            ..path("multipart_json", "POST", "/mp/quotes", "*/*", ([0.6, 0.8, 0.95, 1.0], [1.3, 1.6, 1.75, 1.75]))
        },
        streamed("download", "/dl/exports/x", "application/zip", ([0.9, 0.9, 0.9, 1.0], [2.05, 2.05, 1.95, 1.3])),
        path("query_array", "GET", SECTIONS, "*/*", ([0.82, 0.82, 0.82, 0.82], [1.9, 1.9, 1.9, 1.9])),
        path(
            "json_get",
            "GET",
            "/dl/exports/x/manifest",
            "application/json",
            ([0.85, 0.9, 1.0, 1.0], [1.6, 1.25, 1.1, 1.15]),
        ),
        Path {
            content_type: "application/json",
            body: manifest_body(),
            ..path("json_put", "PUT", "/dl/exports/x/manifest", "*/*", ([0.9, 1.0, 1.0, 1.0], [1.6, 1.35, 1.2, 1.1]))
        },
        streamed(
            "sse",
            "/sse/hives/north/stream",
            "text/event-stream",
            ([1.0, 1.0, 1.0, 1.0], [1.45, 1.2, 1.05, 1.05]),
        ),
        streamed(
            "sse_events",
            "/sse/hives/north/updates",
            "text/event-stream",
            ([0.95, 1.0, 1.0, 1.0], [2.2, 1.6, 1.6, 1.6]),
        ),
        streamed(
            "jsonl",
            "/sse/hives/north/lines",
            "application/jsonl",
            ([0.95, 1.0, 1.0, 1.0], [1.45, 1.2, 1.05, 1.0]),
        ),
        Path {
            content_type: "application/xml",
            body: shipment_body(size),
            ..path("xml", "POST", "/xml/shipments", "application/xml", ([0.65, 0.4, 0.25, 0.25], [1.1, 0.95, 0.9, 0.9]))
        },
        Path {
            content_type: "application/x-www-form-urlencoded",
            body: member_body(),
            ..path("form", "POST", "/val/customers/import", "*/*", ([0.76, 0.76, 0.76, 0.76], [1.7, 1.75, 1.75, 1.75]))
        },
        Path {
            content_type: "application/x-www-form-urlencoded",
            body: address_body(),
            ..path(
                "form_styled",
                "POST",
                "/val/customers/addresses",
                "*/*",
                ([1.0, 1.0, 1.0, 1.0], [1.9, 1.9, 1.9, 1.9]),
            )
        },
        Path {
            content_type: "application/json",
            body: order_body(size, false),
            ..path("json_nested", "POST", "/val/orders", "*/*", ([0.85, 0.95, 1.0, 1.0], [1.7, 1.55, 1.6, 1.6]))
        },
        Path {
            content_type: "application/json",
            body: order_body(size, true),
            refused: true,
            ..path("json_refused", "POST", "/val/orders", "*/*", ([2.25, 2.9, 3.4, 3.5], [3.2, 3.95, 4.25, 4.25]))
        },
        path(
            "json_tagged_get",
            "GET",
            "/val/returns/4",
            "application/json",
            ([0.75, 0.9, 1.0, 1.0], [1.3, 1.05, 0.95, 1.0]),
        ),
        Path {
            content_type: "application/json",
            body: document_body(size),
            ..path("json_union", "POST", "/val/documents", "*/*", ([0.9, 1.0, 1.0, 1.0], [1.45, 1.35, 1.3, 1.3]))
        },
        Path {
            content_type: "application/json",
            body: return_body(size),
            ..path("json_one_of", "POST", "/val/returns", "*/*", ([0.85, 0.95, 1.0, 1.0], [1.5, 1.25, 1.15, 1.15]))
        },
        Path {
            content_type: "application/json",
            body: claim_body(size),
            ..path("json_tagged", "POST", "/val/claims", "*/*", ([0.9, 1.0, 1.0, 1.0], [1.55, 1.3, 1.15, 1.15]))
        },
    ]
}

/// The request with its body in frames, as a socket delivers it. One `Bytes` would cost the server nothing to receive.
fn request(path: &Path) -> Request<Body> {
    let body = path.body.clone();
    let frames: Vec<_> = (0..body.len().div_ceil(FRAME))
        .map(|i| Ok::<_, std::io::Error>(body.slice(i * FRAME..((i + 1) * FRAME).min(body.len()))))
        .collect();
    let mut request = Request::builder()
        .method(path.method)
        .uri(path.uri)
        .header(header::HOST, "localhost")
        .header(header::ACCEPT, path.accept);
    if !path.content_type.is_empty() {
        request = request.header(header::CONTENT_TYPE, path.content_type);
    }
    // No body is no body: hyper gives a `GET` an empty one.
    let body = if frames.is_empty() { Body::empty() } else { Body::from_stream(futures_util::stream::iter(frames)) };
    request.body(body).unwrap_or_default()
}

/// The work of one request of the kind `name` at `size` to the generated server, over a connection of `version`.
///
/// # Panics
/// No kind has that name, or the server does not answer it with a success.
pub fn over_connection(name: &str, version: Version, size: usize) -> Work {
    let (generated, _) = servers::at(size);
    let path = paths(size).into_iter().find(|p| p.name == name).expect("a kind of path");
    connection::work(runtime(), generated, version, move || request(&path))
}

/// Serves one request and collects its whole response. Its status and the frames of its body.
pub async fn serve<S: Serves>(service: &S, path: &Path) -> (u16, usize) {
    let Ok(resp) = service.clone().oneshot(request(path)).await;
    let status = resp.status().as_u16();
    let mut body = resp.into_body();
    let mut frames = 0;
    while let Some(Ok(frame)) = body.frame().await {
        std::hint::black_box(frame);
        frames += 1;
    }
    (status, frames)
}

/// What a side answers in full: its status, its `Content-Type` and its body.
async fn answer<S: Serves>(service: &S, path: &Path) -> (u16, String, Vec<u8>) {
    let Ok(resp) = service.clone().oneshot(request(path)).await;
    let status = resp.status().as_u16();
    let content_type = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let mut body = resp.into_body();
    let mut bytes = Vec::new();
    while let Some(Ok(frame)) = body.frame().await {
        if let Ok(data) = frame.into_data() {
            bytes.extend_from_slice(&data);
        }
    }
    (status, content_type, bytes)
}

/// Both sides succeed, or both refuse a path that is refused, with the same answer: the same status, `Content-Type`
/// and body bytes. Otherwise their costs compare different work.
pub async fn same_answer(generated: &impl Serves, baseline: &Router, path: &Path) -> Result<(), String> {
    let (generated_side, baseline_side) = (answer(generated, path).await, answer(baseline, path).await);
    let at = format!("{} at {}", path.name, table::size(size()));
    if (generated_side.0 >= 300) != path.refused || (baseline_side.0 >= 300) != path.refused {
        return Err(format!("{at}: answered {}, its baseline {}", generated_side.0, baseline_side.0));
    }
    if generated_side.0 != baseline_side.0 || generated_side.1 != baseline_side.1 {
        return Err(format!(
            "{at}: answered {} {:?}, its baseline {} {:?}",
            generated_side.0, generated_side.1, baseline_side.0, baseline_side.1
        ));
    }
    if generated_side.2 != baseline_side.2 {
        let first = generated_side.2.iter().zip(&baseline_side.2).take_while(|(a, b)| a == b).count();
        let (a, b) = (generated_side.2.len(), baseline_side.2.len());
        return Err(format!("{at}: bodies differ from byte {first} ({a} bytes, its baseline {b})"));
    }
    Ok(())
}

/// The mutexes that Honig makes for one request that a generated server answers: the slot of the request body. The
/// baselines make none.
pub const SERVER_LOCKS: u64 = 1;

/// The allocations of a `std::sync::Mutex` on its first lock.
///
/// Where std builds it on a pthread mutex (Apple targets)
/// it boxes one: 1. Where it builds it on a futex (Linux, the CI) none: 0. Honig makes a few per request.
pub fn lock_box() -> u64 {
    let lock = std::sync::Mutex::new(());
    let mark = counting::start();
    drop(std::hint::black_box(&lock).lock());
    mark.stop().0
}

/// Tries of one request whose allocations and heap count: the fewest of them. A first request also builds what is
/// kept for the next.
const TRIES: usize = 3;

/// The allocations and the peak live heap in KiB of one request: the fewest of a few.
pub async fn heap(router: &Router, path: &Path) -> (u64, isize) {
    heap_of(async || {
        serve(router, path).await;
    })
    .await
}

/// [`heap`] of any call.
pub async fn heap_of(once: impl AsyncFn()) -> (u64, isize) {
    let (mut allocs, mut peak) = (u64::MAX, isize::MAX);
    for _ in 0..TRIES {
        let mark = counting::start();
        once().await;
        let (a, p) = mark.stop();
        allocs = allocs.min(a);
        peak = peak.min(p);
    }
    (allocs, peak >> 10)
}

/// The time of one call of `once` in a round of `n`.
async fn round(once: &impl AsyncFn(), n: u32) -> Duration {
    let started = Instant::now();
    for _ in 0..n {
        once().await;
    }
    started.elapsed() / n
}

/// What [`times`] measured: each side's median time of one request and the median ratio of the two.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// The median time of one generated request.
    pub generated: Duration,
    /// The median time of one baseline request.
    pub baseline: Duration,
    /// How many times the time of its baseline the generated path needs.
    pub ratio: f64,
}

/// Pairs of rounds, one of each side in turn. The median ratio of a pair counts: a stall moves it least.
const ROUNDS: usize = 15;
/// About how long one round of the baseline lasts.
const ROUND: Duration = Duration::from_millis(4);
/// Measurements of a side before its ratio stays over its budget.
const ATTEMPTS: usize = 3;

/// [`times_of`] a generated path and its baseline.
pub async fn times(generated: &impl Serves, baseline: &Router, path: &Path, max: f64) -> Timing {
    let head = async || {
        std::hint::black_box(serve(generated, path).await);
    };
    let base = async || {
        std::hint::black_box(serve(baseline, path).await);
    };
    times_of(&head, &base, max).await
}

/// Times two calls: `head`, the generated side, and `base`, its baseline.
///
/// A shared CI runner stalls now and then, so a ratio over `max` is measured again, up to `ATTEMPTS` times in all, and
/// the lowest counts. A real slowdown fails every attempt and a stall does not.
pub async fn times_of(head: &impl AsyncFn(), base: &impl AsyncFn(), max: f64) -> Timing {
    let mut best = pairs(head, base).await;
    for _ in 1..ATTEMPTS {
        if best.ratio <= max {
            break;
        }
        let again = pairs(head, base).await;
        if again.ratio < best.ratio {
            best = again;
        }
    }
    best
}

/// Times [`ROUNDS`] pairs of rounds: one of `head`, then one of `base`. A round lasts about [`ROUND`] for the baseline.
/// The ratio is the median of the ratios of each pair: a stall of the machine slows the two rounds of a pair alike or
/// one pair only, so it barely moves the median.
async fn pairs(head: &impl AsyncFn(), base: &impl AsyncFn()) -> Timing {
    let once = round(base, 1).await.max(Duration::from_nanos(1));
    let n = u32::try_from(ROUND.as_nanos() / once.as_nanos()).unwrap_or(1).clamp(1, 5000);
    let mut pairs = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        pairs.push((round(head, n).await, round(base, n).await));
    }
    let median = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or_default()
    };
    let seconds =
        |side: fn(&(Duration, Duration)) -> Duration| median(pairs.iter().map(|p| side(p).as_secs_f64()).collect());
    Timing {
        generated: Duration::from_secs_f64(seconds(|p| p.0)),
        baseline: Duration::from_secs_f64(seconds(|p| p.1)),
        ratio: median(pairs.iter().map(|(g, b)| g.as_secs_f64() / b.as_secs_f64().max(f64::MIN_POSITIVE)).collect()),
    }
}

/// Honig that requests are served on. One thread: the allocations that it counts are the request's.
///
/// # Panics
///
/// When tokio cannot build it.
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a tokio runtime")
}

#[cfg(test)]
mod tests {
    use super::{Measured, bench_table, print_rows};

    fn rows(ratios: [f64; 4]) -> Vec<Measured> {
        (crate::BENCH_SIZES.into_iter().zip(ratios))
            .map(|(size, ratio)| Measured { path: "json_get", size, sides: [1.0, 1.0], ratio, max: 1.5 })
            .collect()
    }

    /// The name is the key of what `main` measured, and the sizes of one name are judged together.
    #[test]
    fn each_kind_has_its_own_name() {
        let mut names: Vec<_> = super::paths(crate::BENCH_SIZES[0]).iter().map(|p| p.name).collect();
        names.sort_unstable();
        let repeated: Vec<_> = names.windows(2).filter(|pair| pair[0] == pair[1]).collect();
        assert!(repeated.is_empty(), "{repeated:?}");
    }

    /// The noise of the runner puts one or two sizes of a kind a little over their budget: the run passes.
    #[test]
    fn noise_at_two_sizes_passes() {
        let table = bench_table("head_µs", "base_µs", None, "99999.9");
        assert!(print_rows(&table, 1, rows([1.53, 1.55, 1.2, 1.1]), None).is_empty());
    }

    /// A change to a kind puts three sizes over, or one far over: the run fails.
    #[test]
    fn a_slower_kind_fails() {
        let table = bench_table("head_µs", "base_µs", None, "99999.9");
        assert_eq!(print_rows(&table, 1, rows([1.53, 1.55, 1.52, 1.1]), None).len(), 3);
        assert_eq!(print_rows(&table, 1, rows([1.7, 1.2, 1.2, 1.1]), None).len(), 1);
    }
}
