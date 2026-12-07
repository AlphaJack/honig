//! The soak bench: the memory of the process in RAM or in swap, not only the peak heap that `benches/memory.rs`
//! judges. Eight tasks send every kind of request at sizes from 1 KiB to 16 MiB in a pseudo-random order for a minute,
//! under the system allocator that a user gets. A heap freed into fragments cannot give its pages back, so the process
//! stays large once the load stops. The lowest size within [`SETTLE`] after the soak must stay within [`IDLE_RATIO`]
//! times that of the hand-rolled baseline, plus [`IDLE_SLACK_KIB`]. An allocator gives pages back seconds after they
//! are freed, so a single sample right after the load says little. Each side runs in a process of its own, so neither
//! keeps the pages of the other.
//!
//! - `cargo bench -p e2e --bench soak`: both sides, about three minutes.
//! - `cargo bench -p e2e --bench soak -- 300`: a soak of 300 seconds.

use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The sizes of the mix. The largest is many times the frame of a body, so a buffered body takes large allocations.
const SIZES: [usize; 4] = [1 << 10, 64 << 10, 1 << 20, 16 << 20];
/// The requests in flight at once.
const TASKS: usize = 8;
/// How long the soak lasts when no length is given, in seconds.
const SOAK_SECS: u64 = 60;
/// How often the size is sampled during the soak and after it.
const SAMPLE: Duration = Duration::from_secs(1);
/// How long after the soak the lowest size is looked for.
const SETTLE: Duration = Duration::from_secs(30);
/// At most how many times the idle size of the baseline the generated side keeps.
const IDLE_RATIO: f64 = 1.5;
/// What the generated side may keep beyond [`IDLE_RATIO`]: the baseline's idle size is a few MiB, where one buffer
/// more would fail a ratio alone.
const IDLE_SLACK_KIB: u64 = 16 << 10;
/// The line that a side prints for the parent: start, peak and idle in KiB.
const REPORT: &str = "soak-report";

/// The memory of this process in KiB, in RAM or in swap. A resident size alone drops when the system swaps idle pages
/// out, and a heap that keeps them looks small. Linux shows it in `/proc`, macOS as the footprint.
fn memory_kib() -> Option<u64> {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        let kib = |key: &str| -> Option<u64> {
            status.lines().find_map(|l| l.strip_prefix(key))?.trim().strip_suffix("kB")?.trim().parse().ok()
        };
        return Some(kib("VmRSS:")? + kib("VmSwap:")?);
    }
    let pid = std::process::id().to_string();
    let output = Command::new("footprint").args(["-f", "bytes", "-p", &pid]).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let bytes: u64 = text.split_once("Footprint: ")?.1.split_once(' ')?.0.parse().ok()?;
    Some(bytes >> 10)
}

/// Runs one side, `generated` or `baseline`, and prints its [`REPORT`] line.
fn soak_side(side: &str, length: Duration) -> ExitCode {
    let mut requests = vec![];
    for size in SIZES {
        let (generated, baseline) = cost::at(size);
        let router = if side == "generated" { generated } else { baseline };
        requests.extend(cost::paths(size).into_iter().map(|path| (size, router.clone(), path)));
    }
    let requests = Arc::new(requests);
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build() else {
        eprintln!("{side}: no tokio runtime");
        return ExitCode::FAILURE;
    };
    let Some(start) = memory_kib() else {
        eprintln!("{side}: no size of the memory on this system");
        return ExitCode::FAILURE;
    };
    let deadline = Instant::now() + length;
    let tasks: Vec<_> = (0..TASKS)
        .map(|task| {
            let requests = Arc::clone(&requests);
            runtime.spawn(async move {
                // A linear congruential generator: the same order on every run, different for each task.
                let mut state = u64::try_from(task).unwrap_or_default().wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
                while Instant::now() < deadline {
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let index = usize::try_from(state >> 33).unwrap_or_default() % requests.len();
                    let (size, router, path) = &requests[index];
                    cost::SIZE.store(*size, Ordering::Relaxed);
                    cost::serve(router, path).await;
                }
            })
        })
        .collect();
    let mut peak = start;
    while Instant::now() < deadline {
        std::thread::sleep(SAMPLE);
        peak = peak.max(memory_kib().unwrap_or(peak));
    }
    runtime.block_on(async {
        for task in tasks {
            let _ = task.await;
        }
    });
    let settled = Instant::now() + SETTLE;
    let mut idle = peak;
    while Instant::now() < settled {
        std::thread::sleep(SAMPLE);
        idle = idle.min(memory_kib().unwrap_or(idle));
    }
    println!("{REPORT} {start} {peak} {idle}");
    ExitCode::SUCCESS
}

/// Runs `side` in a process of its own. Its start, peak and idle size in KiB.
fn run_side(side: &str, length: Duration) -> Option<[u64; 3]> {
    let output = Command::new(std::env::current_exe().ok()?)
        .args(["--side", side, &length.as_secs().to_string()])
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().find_map(|l| l.strip_prefix(REPORT))?;
    let mut numbers = line.split_whitespace().filter_map(|n| n.parse().ok());
    Some([numbers.next()?, numbers.next()?, numbers.next()?])
}

fn main() -> ExitCode {
    // `cargo bench` passes `--bench`.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let length = Duration::from_secs(args.iter().find_map(|a| a.parse().ok()).unwrap_or(SOAK_SECS));
    if let Some(side) = args.iter().position(|a| a == "--side").and_then(|i| args.get(i + 1)) {
        return soak_side(side, length);
    }
    println!("{}s soak; idle at most {IDLE_RATIO} times the baseline's and {IDLE_SLACK_KIB} KiB", length.as_secs());
    let (Some(generated), Some(baseline)) = (run_side("generated", length), run_side("baseline", length)) else {
        println!("FAIL: a side gave no report");
        return ExitCode::FAILURE;
    };
    for (side, [start, peak, idle]) in [("generated", generated), ("baseline", baseline)] {
        println!("{side}: start {start} KiB, peak {peak} KiB, idle {idle} KiB");
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a size in KiB is far below 2^52")]
    let max = (baseline[2] as f64 * IDLE_RATIO) as u64 + IDLE_SLACK_KIB;
    let over = generated[2] > max;
    println!("generated idle {} KiB, at most {max} KiB: {}", generated[2], if over { "FAIL" } else { "ok" });
    if over { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
