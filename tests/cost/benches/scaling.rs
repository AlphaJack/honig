//! How the cost of decoding into generated types grows with the body: a body of `n` bytes must not cost more than
//! `n^1.3`. Honig's scaling bench uses hand-written types only. Here the types are the ones the generator
//! writes, so a union that tries each branch on every level of a recursive value shows. Counted by callgrind: see
//! `tests/bench-support/src/callgrind.rs`.
//!
//! The `http1` and `http2` paths send a request to a generated server through hyper: a body collected or streamed, each
//! way, and a stream of events.

use bench_support::{Path, Work, callgrind};
use cost::v32_validation::api::types;
use honig::__private::json_decode;
use honig::http::Version;
use serde_json::{Value, json};

/// Body sizes in bytes, each 4 times the one before.
const SIZES: [usize; 3] = [16 << 10, 64 << 10, 256 << 10];
/// About how many bytes of body one node of a tree needs.
const NODE_BYTES: usize = 20;

/// A node of `validation.yaml`'s `Tree`: its children and an `x` that tells the two branches apart. Only the type of
/// `x` does, after the children: a union that decoded the children again for each branch doubles per level.
fn node(children: &[Value], i: usize) -> Value {
    if i.is_multiple_of(2) {
        json!({"items": children, "x": i})
    } else {
        json!({"items": children, "x": i.to_string()})
    }
}

/// A balanced binary tree of about `count` nodes: its depth grows as the logarithm of its size.
fn binary(count: usize, at: usize) -> Value {
    if count <= 1 {
        return node(&[], at);
    }
    let half = (count - 1) / 2;
    node(&[binary(half, 2 * at + 1), binary(count - 1 - half, 2 * at + 2)], at)
}

/// A root with about `count` leaves.
fn wide(count: usize) -> Value {
    node(&(0..count).map(|i| node(&[], i)).collect::<Vec<_>>(), 0)
}

/// Decoding `body` into a `Tree` as a server decodes a request.
fn decode(body: &Value) -> (usize, Work) {
    let bytes = serde_json::to_vec(body).unwrap_or_default();
    let len = bytes.len();
    let work: Work = Box::new(move || {
        std::hint::black_box(json_decode::<types::Tree, _>(Some(200), &bytes).ok());
    });
    (len, work)
}

/// A request of the kind `name` over an HTTP/1.1 connection.
fn http1(name: &str, size: usize) -> (usize, Work) {
    (size, cost::over_connection(name, Version::HTTP_11, size))
}

/// A request of the kind `name` over an HTTP/2 connection.
fn http2(name: &str, size: usize) -> (usize, Work) {
    (size, cost::over_connection(name, Version::HTTP_2, size))
}

const PATHS: &[Path] = &[
    Path { name: "tree_binary", prepare: |size| decode(&binary(size / NODE_BYTES, 0)) },
    Path { name: "tree_wide", prepare: |size| decode(&wide(size / NODE_BYTES)) },
    Path { name: "http1_json_get", prepare: |size| http1("json_get", size) },
    Path { name: "http1_json_put", prepare: |size| http1("json_put", size) },
    Path { name: "http1_upload", prepare: |size| http1("upload", size) },
    Path { name: "http1_download", prepare: |size| http1("download", size) },
    Path { name: "http1_sse", prepare: |size| http1("sse", size) },
    Path { name: "http2_json_get", prepare: |size| http2("json_get", size) },
    Path { name: "http2_json_put", prepare: |size| http2("json_put", size) },
    Path { name: "http2_upload", prepare: |size| http2("upload", size) },
    Path { name: "http2_download", prepare: |size| http2("download", size) },
    Path { name: "http2_sse", prepare: |size| http2("sse", size) },
];

bench_support::fixed_seed!();

fn main() -> std::process::ExitCode {
    callgrind::main("scaling-e2e", PATHS, &SIZES)
}
