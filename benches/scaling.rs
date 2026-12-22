//! How the generator's cost grows with the description: a description of `n` bytes, as schemas and the operations
//! that return them, must not cost more than `n^1.3` in any phase. The shapes: chains of `$ref`, of `anyOf`, of nested
//! `oneOf`, of `allOf` and of `anyOf` with `unevaluatedProperties`, a ring of `anyOf`, the first for a lenient client,
//! and operations that repeat one nested inline schema. One run per size counts each phase (load, ir, emit, print)
//! apart, so a phase that grows too fast shows by name. Counted by callgrind: see
//! `tests/bench-support/src/callgrind.rs`.

#![expect(clippy::disallowed_methods, reason = "writes the description the generator loads")]

// The library under one name, whatever the package is called.
extern crate cargo_honig as generator;

use serde_json::Value;

#[path = "support/shapes.rs"]
mod shapes;

use bench_support::{Phased, Work, built, callgrind, phase};

/// Description sizes in bytes, each 4 times the one before. Small: each function is judged on its own cost, which shows
/// a quadratic one long before it outweighs the rest of its phase.
const SIZES: [usize; 3] = [4 << 10, 16 << 10, 64 << 10];
/// The phases of the generator in the order they run, each counted alone.
const PHASES: &[&str] = &["load", "ir", "emit", "print"];

/// Every phase of the generator on the description that `shape` builds for `size`, written to a file of its own.
fn run(shape: fn(usize) -> Value, size: usize) -> (usize, Work) {
    run_with(shape, size, true)
}

/// [`run`] for a lenient client (`client = { allow_unknown_values = true }`) when `strict` is false: every enum, closed
/// struct and tagged union splits into a type for requests and one for responses.
fn run_with(shape: fn(usize) -> Value, size: usize, strict: bool) -> (usize, Work) {
    use generator::__private::phases;
    let text = shape(size).to_string();
    let file = std::env::temp_dir().join(format!("scaling-{}-{}.json", text.len(), std::process::id()));
    std::fs::write(&file, &text).ok();
    let mut opts = generator::__private::Options::default();
    if let Some(client) = &mut opts.client {
        client.allow_unknown_values = !strict;
    }
    let specs = vec![file];
    let work: Work = Box::new(move || {
        let loaded = built(phase(|| phases::load(&specs, &opts)));
        let ir = phase(|| phases::ir(&loaded, &opts));
        let trees = phase(|| phases::emit(&ir, &opts));
        built(phase(|| phases::print(&loaded, ir, trees, &opts)));
    });
    (text.len(), work)
}

const PATHS: &[Phased] = &[
    Phased { name: "ref", phases: PHASES, prepare: |size| run(shapes::reference, size) },
    Phased { name: "any_of", phases: PHASES, prepare: |size| run(shapes::any_of, size) },
    Phased { name: "one_of", phases: PHASES, prepare: |size| run(shapes::one_of, size) },
    Phased { name: "all_of", phases: PHASES, prepare: |size| run(shapes::all_of, size) },
    Phased { name: "lenient_ref", phases: PHASES, prepare: |size| run_with(shapes::reference, size, false) },
    Phased { name: "any_of_ring", phases: PHASES, prepare: |size| run(shapes::ring, size) },
    Phased { name: "unevaluated", phases: PHASES, prepare: |size| run(shapes::unevaluated, size) },
    Phased { name: "aliases", phases: PHASES, prepare: |size| run(shapes::aliases, size) },
];

fn main() -> std::process::ExitCode {
    callgrind::main_phased("scaling-generator", PATHS, &SIZES)
}
