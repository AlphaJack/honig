//! How many allocations `uniqueItems` adds to a body read as it arrives. A global allocator counts them. So the number
//! is exact and the same on every machine. It is its own test binary because the allocator is process-wide.

#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

use bench_support::counting::{self, Counting};
use futures_util::StreamExt;
use honig::__private::{Framing, Limits, block_on};
use honig::{Blob, Items};
use serde::{Deserialize, Serialize};

#[global_allocator]
static ALLOC: Counting = Counting;

#[derive(Debug, Serialize, Deserialize)]
struct Line {
    sku: u64,
    quantity: u64,
    price: f64,
}

/// The lines of the body.
const LINES: u64 = 100;

/// The allocations that reading every line of the body takes, held to `limits`.
fn read(limits: Limits) -> u64 {
    let body: String = (0..LINES).map(|n| format!("{{\"sku\":{n},\"quantity\":2,\"price\":9.5}}\n")).collect();
    let body = Blob::stream(futures_util::stream::iter([body.into_bytes()])).into_body();
    let mut items = Items::<Line>::received(&[], body.chunks(), Framing::JsonLines).unwrap().limited(limits).unwrap();
    let mark = counting::start();
    let mut read = 0;
    while let Some(line) = block_on(items.next()) {
        line.unwrap();
        read += 1;
    }
    let (allocations, _) = mark.stop();
    assert_eq!(read, LINES);
    allocations
}

#[test]
fn unique_items_hash_each_item_as_it_is_written() {
    let plain = read(Limits::default());
    let unique = read(Limits { unique: true, ..Limits::default() });
    let added = unique - plain;
    println!("{LINES} lines: {plain} allocations, {unique} with `uniqueItems`");
    // The JSON tree of each item (one more with `serde_json/preserve_order`, which the workspace turns on), the sorted
    // members of its object and the set of what was seen.
    assert!(added <= 7 * LINES, "`uniqueItems` added {added} allocations for {LINES} lines");
}
