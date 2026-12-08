//! What the benches of the generator and of Honig share: the [`Path`] a bench times, or the [`Phased`] path whose
//! phases it counts apart, [`callgrind::main`] and [`callgrind::main_phased`], which fail when the cost grows faster
//! than its input allows, and the [`table`] that the benches print.

pub mod callgrind;
pub mod counting;
mod functions;
mod path;
pub mod results;
pub mod table;
pub mod timed;

pub use functions::to_f64;
pub use path::{Path, Phased, Work, phase};

/// Returns the input that a bench built for itself.
///
/// # Panics
/// `r` is an error: a bug of the bench.
pub fn built<T, E: std::fmt::Debug>(r: Result<T, E>) -> T {
    r.unwrap_or_else(|e| panic!("bench input: {e:?}"))
}
