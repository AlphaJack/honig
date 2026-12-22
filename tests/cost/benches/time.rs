//! The time bench of a pull request: no kind of path needs more than its `max_time` times the time of its
//! hand-rolled baseline at any of `cost::BENCH_SIZES`. Both run in turn in one process, so the speed of the machine
//! cancels out of the ratio. It needs a release build: `cargo bench -p cost --bench time`. `tests/allocations.rs` counts
//! allocations.

use std::time::{Duration, Instant};

#[global_allocator]
static GLOBAL: bench_support::counting::Counting = bench_support::counting::Counting;

fn main() -> std::process::ExitCode {
    let started = Instant::now();
    let runtime = cost::runtime();
    let table = cost::bench_table("head_µs", "base_µs", Some("main_µs"), "99999.9");
    let (mut rows, mut failed) = (vec![], vec![]);
    for (at, size) in cost::BENCH_SIZES.into_iter().enumerate() {
        let (generated, baseline) = cost::servers::at(size);
        let (bare, bare_baseline, bare_path) = cost::servers::bare(size);
        let measured =
            cost::paths(size).into_iter().map(|path| row(&runtime, &generated, &baseline, &path, (at, size)));
        for measured in measured.chain([row(&runtime, &bare, &bare_baseline, &bare_path, (at, size))]) {
            match measured {
                Ok(measured) => rows.push(measured),
                Err(e) => failed.push(e),
            }
        }
    }
    for socket in &cost::websocket::SOCKETS {
        rows.push(socket_row(&runtime, socket));
    }
    cost::finish("time", &table, rows, failed, started)
}

/// Times `path` on the generated side and on its baseline at `size`, the `at`th of `cost::BENCH_SIZES`, once both
/// sides give the same answer.
fn row(
    runtime: &tokio::runtime::Runtime,
    generated: &impl cost::Serves,
    baseline: &axum::Router,
    path: &cost::Path,
    (at, size): (usize, usize),
) -> Result<cost::Measured, String> {
    let max = path.max_time[at];
    let timing = runtime.block_on(async {
        cost::same_answer(generated, baseline, path).await?;
        Ok::<_, String>(cost::times(generated, baseline, path, max).await)
    })?;
    let micros = |d: Duration| d.as_secs_f64() * 1e6;
    let sides = [micros(timing.generated), micros(timing.baseline)];
    Ok(cost::Measured { path: path.name, size, sides, ratio: timing.ratio, max })
}

/// Times one WebSocket connection of `socket` on the generated server and on its axum baseline.
fn socket_row(runtime: &tokio::runtime::Runtime, socket: &cost::websocket::Socket) -> cost::Measured {
    use cost::websocket::{baseline, connection, generated};
    let timing = runtime.block_on(async {
        let generated_side = async || connection(generated(), socket, None).await;
        let baseline_side = async || connection(baseline(), socket, None).await;
        cost::times_of(&generated_side, &baseline_side, socket.max_time).await
    });
    let micros = |d: Duration| d.as_secs_f64() * 1e6;
    let sides = [micros(timing.generated), micros(timing.baseline)];
    cost::Measured { path: socket.name, size: cost::websocket::SIZE, sides, ratio: timing.ratio, max: socket.max_time }
}
