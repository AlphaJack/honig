//! `cargo honig`.

// The library under one name whatever the package is called.
extern crate cargo_honig as generator;

use std::process::ExitCode;

/// Faster than the allocator of the system on the many small allocations of a large description.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    generator::run(std::env::args().skip(1))
}
