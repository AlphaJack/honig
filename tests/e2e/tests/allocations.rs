//! The allocation bench of a pull request: no kind of path makes more than its `max_allocs` times the allocations of
//! its hand-rolled baseline, each budget at its size of `cost::BENCH_SIZES`. Counts do not depend on the machine or the
//! build, so it runs with the other tests. The one exception is the box of each `std::sync::Mutex` on Apple targets: it
//! is subtracted from the count of the generated side (`cost::lock_box`), so the budgets set on the CI apply on a Mac
//! too. An extra copy of a body or a round trip through `serde_json::Value` shows here. `benches/time.rs` times the
//! same paths.

use bench_support::to_f64;
use honig::__private::json_decode;
use honig::Body;
use honig::ByteStream;
use honig::Bytes;
use honig::ReqwestTransport;
use honig::http::Request;

#[global_allocator]
static GLOBAL: bench_support::counting::Counting = bench_support::counting::Counting;
use cost::roundtrip;

/// Those of a roundtrip: the slot of the body that the generated client sends too.
const ROUNDTRIP_LOCKS: u64 = cost::SERVER_LOCKS + 1;

#[test]
fn no_generated_path_allocates_much_more_than_its_baseline() {
    let runtime = cost::runtime();
    let mut failed = vec![];
    let table = cost::bench_table("head_allocs", "base_allocs", None, "999999");
    let mut rows = vec![];
    for size in cost::BENCH_SIZES {
        let (generated, baseline) = cost::servers::at(size);
        for path in cost::paths(size) {
            let (allocs, baseline_allocs) = runtime.block_on(async {
                cost::same_answer(&generated, &baseline, &path).await.unwrap();
                (cost::heap(&generated, &path).await.0, cost::heap(&baseline, &path).await.0)
            });
            let allocs = allocs.saturating_sub(cost::SERVER_LOCKS * cost::lock_box());
            let ratio = to_f64(allocs) / to_f64(baseline_allocs.max(1));
            let sides = [to_f64(allocs), to_f64(baseline_allocs)];
            let max = cost::allocs_at(&path.max_allocs, size);
            rows.push(cost::Measured { path: path.name, size, sides, ratio, max });
        }
    }
    failed.extend(cost::print_rows(&table, 0, rows, None));
    assert!(failed.is_empty(), "more allocations than the budget:\n{}", failed.join("\n"));
}

/// The same of a roundtrip: the generated client and server against a hand-rolled client and server.
#[test]
fn no_generated_roundtrip_allocates_much_more_than_its_baseline() {
    let runtime = cost::runtime();
    let mut failed = vec![];
    let table = cost::bench_table("head_allocs", "base_allocs", None, "999999");
    let mut rows = vec![];
    for size in cost::BENCH_SIZES {
        let (head, base) = roundtrip::at(size, roundtrip::Server::Generated);
        for trip in &roundtrip::TRIPS {
            let (allocs, baseline_allocs) = runtime.block_on(async {
                roundtrip::same_answer(&head, &base, trip.kind).await.unwrap();
                let generated_side = cost::heap_of(async || {
                    roundtrip::head(&head, trip.kind).await.ok();
                });
                let baseline_side = cost::heap_of(async || {
                    roundtrip::base(&base, trip.kind).await.ok();
                });
                (generated_side.await.0, baseline_side.await.0)
            });
            let allocs = allocs.saturating_sub(ROUNDTRIP_LOCKS * cost::lock_box());
            let ratio = to_f64(allocs) / to_f64(baseline_allocs.max(1));
            let sides = [to_f64(allocs), to_f64(baseline_allocs)];
            let max = cost::allocs_at(&trip.max_allocs, size);
            rows.push(cost::Measured { path: trip.kind.name(), size, sides, ratio, max });
        }
    }
    failed.extend(cost::print_rows(&table, 0, rows, None));
    assert!(failed.is_empty(), "more allocations than the budget:\n{}", failed.join("\n"));
}

/// The same of a WebSocket connection: the generated server of a channel against a hand-written axum socket.
#[test]
fn no_generated_socket_allocates_much_more_than_its_baseline() {
    use cost::websocket::{SIZE, SOCKETS, baseline, connection, generated, same_answer};
    let runtime = cost::runtime();
    let table = cost::bench_table("head_allocs", "base_allocs", None, "999999");
    let mut rows = vec![];
    for socket in &SOCKETS {
        let (allocs, baseline_allocs) = runtime.block_on(async {
            same_answer(socket).await.unwrap();
            let generated_side = cost::heap_of(async || connection(generated(), socket, None).await);
            let baseline_side = cost::heap_of(async || connection(baseline(), socket, None).await);
            (generated_side.await.0, baseline_side.await.0)
        });
        let ratio = to_f64(allocs) / to_f64(baseline_allocs.max(1));
        let sides = [to_f64(allocs), to_f64(baseline_allocs)];
        rows.push(cost::Measured { path: socket.name, size: SIZE, sides, ratio, max: socket.max_allocs });
    }
    let failed = cost::print_rows(&table, 0, rows, None);
    assert!(failed.is_empty(), "more allocations than the budget:\n{}", failed.join("\n"));
}

/// Collecting a binary body keeps one copy of it, plus the chunks while they arrive: no buffer grows by doubling and
/// none is copied again. With a known length the buffer is reserved once; a body of one chunk is not copied at all.
#[test]
fn a_collected_body_is_copied_at_most_once() {
    const CHUNK: usize = 256 * 1024;
    const CHUNKS: usize = 16;
    let body = |len: Option<u64>, chunks: usize| {
        let pieces = (0..chunks).map(|_| Ok(Bytes::from(vec![7_u8; CHUNK])));
        Body::stream(ByteStream::chunks(futures_util::stream::iter(pieces), len))
    };
    let runtime = cost::runtime();
    let peak = |len: Option<u64>, chunks: usize| {
        runtime
            .block_on(cost::heap_of(async || {
                assert_eq!(body(len, chunks).collect().await.unwrap().len(), chunks * CHUNK);
            }))
            .1
    };
    let size_kib = isize::try_from(CHUNKS * CHUNK / 1024).unwrap();
    let known = peak(Some((CHUNKS * CHUNK) as u64), CHUNKS);
    let unknown = peak(None, CHUNKS);
    let one = peak(None, 1);
    let chunk_kib = isize::try_from(CHUNK / 1024).unwrap();
    // The first two chunks are held when the buffer is reserved: one chunk alone is not copied.
    assert!(known <= size_kib + 2 * chunk_kib, "a known length: {known} KiB for {size_kib} KiB");
    assert!(unknown * 10 <= size_kib * 16 + chunk_kib * 10, "no second copy: {unknown} KiB for {size_kib} KiB");
    assert!(one <= chunk_kib, "one chunk is not copied: {one} KiB for {chunk_kib} KiB");
}

/// `contains` tries each parcel and only asks whether it matches: one that does not costs no error text.
#[test]
fn a_parcel_that_does_not_match_contains_writes_no_error() {
    const PARCELS: usize = 1000;
    let body = format!(r#"[{{"fragile":true}}{}]"#, r#",{"fragile":false}"#.repeat(PARCELS - 1));
    let mark = bench_support::counting::start();
    let parcels: e2e::v32_validation::api::types::ShipmentElseParcels =
        json_decode(Some(200), body.as_bytes()).unwrap();
    let (allocations, _) = mark.stop();
    assert_eq!(serde_json::to_string(&parcels).unwrap(), body);
    assert!(allocations <= 4 * PARCELS as u64 + 10, "{allocations} allocations for {PARCELS} parcels");
}

/// A download whose `Content-Length` the server states is collected into one buffer of that size: the reqwest
/// transport hands the length on, so the buffer never grows.
#[test]
fn a_download_of_a_stated_length_is_collected_without_growing() {
    use honig::Service as _;
    const LEN: usize = 16 << 20;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let server = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        server.block_on(async move {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let app = axum::Router::new().route("/blob", axum::routing::get(|| async { vec![7_u8; LEN] }));
            axum::serve(listener, app).await.unwrap();
        });
    });
    let runtime = cost::runtime();
    let transport = ReqwestTransport::new();
    let peak = runtime
        .block_on(cost::heap_of(async || {
            let req = Request::get(format!("http://{addr}/blob")).body(Body::default()).unwrap();
            let resp = transport.clone().call(req).await.unwrap();
            assert_eq!(resp.into_body().collect().await.unwrap().len(), LEN);
        }))
        .1;
    // Two frames on top of the body at most. A buffer that grows by doubling reaches nearly twice the body.
    assert!(peak * 4 <= isize::try_from(LEN / 1024).unwrap() * 5, "{peak} KiB for {} KiB", LEN / 1024);
}

/// The futures of a request are boxed once each, so their size is heap: a `GET` without a body peaks at about 6000
/// bytes. A future that grows (an argument stored twice, a large local held across an `.await`) shows here.
#[test]
fn the_futures_of_a_request_stay_small() {
    const MAX_PEAK: isize = 6200;
    let runtime = cost::runtime();
    let (generated, _) = cost::servers::at(256);
    let path = cost::paths(256).into_iter().find(|p| p.name == "json_get").expect("the json_get path");
    let peak = (0..3)
        .map(|_| {
            let mark = bench_support::counting::start();
            runtime.block_on(cost::serve(&generated, &path));
            mark.stop().1
        })
        .min()
        .unwrap_or_default();
    assert!(peak <= MAX_PEAK, "one request peaks at {peak} bytes");
}
