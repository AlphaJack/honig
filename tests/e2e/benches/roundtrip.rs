//! The roundtrip bench: business code calls the generated client and gets its answer back, against a hand-rolled
//! client. Both send to the same hand-rolled server, so the ratio is the clients alone: `benches/time.rs` times the
//! server. No kind needs more than its `max_time` times its baseline at any of `cost::BENCH_SIZES`. It needs a
//! release build: `cargo bench -p e2e --bench roundtrip`.

use std::time::{Duration, Instant};

#[global_allocator]
static GLOBAL: bench_support::counting::Counting = bench_support::counting::Counting;
use cost::roundtrip;

/// Pairs of rounds, one of each side in turn. The median ratio of a pair counts: a stall moves it least.
const ROUNDS: usize = 15;
/// About how long one round of one side lasts.
const ROUND: Duration = Duration::from_millis(4);

fn main() -> std::process::ExitCode {
    let started = Instant::now();
    let runtime = cost::runtime();
    let mut failed = vec![];
    let table = cost::bench_table("head_µs", "base_µs", Some("main_µs"), "99999.9");
    let mut rows = vec![];
    for (at, size) in cost::BENCH_SIZES.into_iter().enumerate() {
        let (head, base) = roundtrip::at(size, roundtrip::Server::Baseline);
        for trip in &roundtrip::TRIPS {
            let measured = runtime.block_on(async {
                roundtrip::same_answer(&head, &base, trip.kind).await?;
                let ours = async || {
                    std::hint::black_box(roundtrip::head(&head, trip.kind).await.ok());
                };
                let theirs = async || {
                    std::hint::black_box(roundtrip::base(&base, trip.kind).await.ok());
                };
                Ok::<_, String>(cost::times_of(&ours, &theirs, ROUNDS, ROUND).await)
            });
            let timing = match measured {
                Ok(timing) => timing,
                Err(e) => {
                    failed.push(e);
                    continue;
                }
            };
            let micros = |d: Duration| d.as_secs_f64() * 1e6;
            let sides = [micros(timing.generated), micros(timing.baseline)];
            let max = trip.max_time[at];
            rows.push(cost::Measured { path: trip.kind.name(), size, sides, ratio: timing.ratio, max });
        }
    }
    cost::finish("roundtrip", &table, rows, failed, started)
}
