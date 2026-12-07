//! The codecs of Honig from 256 B to 16 MiB with one bench per path of [`paths::PATHS`]. Throughput is per input
//! byte. Run it with and without `--features simd` to see what SIMD JSON changes.

#[path = "support/paths.rs"]
mod paths;

use std::fmt;

use bench_support::timed::{self, SIZES};
use divan::Bencher;
use divan::counter::BytesCount;

fn main() {
    timed::main(20);
}

/// One path at one size.
struct Case {
    path: &'static bench_support::Path,
    size: usize,
}

impl fmt::Display for Case {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.path.name, self.size)
    }
}

fn cases() -> Vec<Case> {
    paths::PATHS.iter().flat_map(|path| SIZES.map(|size| Case { path, size })).collect()
}

#[divan::bench(args = cases())]
fn codec(b: Bencher<'_, '_>, case: &Case) {
    let (bytes, mut work) = (case.path.prepare)(case.size);
    b.counter(BytesCount::new(bytes)).bench_local(&mut work);
}
