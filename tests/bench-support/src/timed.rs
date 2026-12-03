//! What the timed benches of Honig share: the sizes of their input and the time cap of each run.

use std::time::Duration;

/// The input sizes of a timed bench: 256 B to 16 MiB.
pub const SIZES: [usize; 5] = [256, 8 << 10, 128 << 10, 2 << 20, 16 << 20];

/// Runs the benches of the binary with `samples` per bench and size.
///
/// A time cap per bench and size keeps a whole run to seconds: a slow path shows as few samples and not as a wait.
/// Options on the command line (`--max-time 30` to profile one) override these.
pub fn main(samples: u32) {
    divan::Divan::default().sample_count(samples).max_time(Duration::from_millis(200)).config_with_args().main();
}
