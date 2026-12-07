//! The time bench of a pull request: no kind of path needs more than its `max_time` times the time of its
//! hand-rolled baseline at any of `cost::BENCH_SIZES`. Both run in turn in one process, so the speed of the machine
//! cancels out of the ratio. It needs a release build: `cargo bench -p e2e --bench time`. `tests/allocations.rs` counts
//! allocations.

use std::time::{Duration, Instant};

#[global_allocator]
static GLOBAL: bench_support::counting::Counting = bench_support::counting::Counting;

/// Pairs of rounds, one of each side in turn. The median ratio of a pair counts: a stall moves it least.
const ROUNDS: usize = 15;
/// About how long one round of one side lasts.
const ROUND: Duration = Duration::from_millis(4);
/// Measurements of a path before it fails.
const ATTEMPTS: usize = 3;

fn main() -> std::process::ExitCode {
    let started = Instant::now();
    let runtime = cost::runtime();
    let mut failed = vec![];
    let table = cost::bench_table("head_µs", "base_µs", Some("main_µs"), "99999.9");
    let mut rows = vec![];
    for (at, size) in cost::BENCH_SIZES.into_iter().enumerate() {
        let (generated, baseline) = cost::at(size);
        for path in cost::paths(size) {
            let max = path.max_time[at];
            let measured = runtime.block_on(async {
                cost::same_answer(&generated, &baseline, &path).await?;
                // A shared CI runner stalls now and then. A path over its limit is measured again. A real slowdown
                // fails every attempt and a stall does not.
                let mut best = cost::times(&generated, &baseline, &path, ROUNDS, ROUND).await;
                for _ in 1..ATTEMPTS {
                    if best.ratio <= max {
                        break;
                    }
                    let again = cost::times(&generated, &baseline, &path, ROUNDS, ROUND).await;
                    if again.ratio < best.ratio {
                        best = again;
                    }
                }
                Ok::<_, String>(best)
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
            rows.push(cost::Measured { path: path.name, size, sides, ratio: timing.ratio, max });
        }
    }
    cost::finish("time", &table, rows, failed, started)
}
