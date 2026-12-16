//! How many allocations decoding a styled parameter takes. A global allocator counts them. So the number is exact and
//! the same on every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::{Explode, Shape, Style, decode_path};

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn a_list_without_percent_signs_is_not_copied_to_decode_it() {
    let raw = ".gold.silver.bronze.iron.copper.tin.lead.zinc";
    let mark = counting::start();
    let value = decode_path(raw, "/sku", Style::Label, Shape::Array, Explode(true)).unwrap();
    let (allocations, _) = mark.stop();
    assert_eq!(value.as_array().map(Vec::len), Some(8));
    // One string per item and the list, which grows twice on its way to 8.
    assert!(allocations <= 10, "8 items took {allocations} allocations");
}
