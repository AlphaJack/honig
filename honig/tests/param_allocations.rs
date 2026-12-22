//! How many allocations decoding a styled parameter or a form takes. A global allocator counts them. So the number is exact and
//! the same on every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::{Explode, Shape, Style, decode_path, form_decode};
use serde::Deserialize;

#[global_allocator]
static ALLOC: Counting = Counting;

#[derive(Deserialize)]
struct Cart {
    order: Order,
}

#[derive(Deserialize)]
struct Order {
    quantities: Vec<u64>,
}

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

#[test]
fn json_in_a_form_field_decodes_without_a_value_tree() {
    let numbers = vec!["1"; 1000].join(",");
    let body = format!(r#"order={{"quantities":[{numbers}],"note":{{"a":"b","c":"d"}}}}"#);
    let mark = counting::start();
    let cart = form_decode::<Cart, _>(None, body.as_bytes()).unwrap();
    let (allocations, _) = mark.stop();
    assert_eq!(cart.order.quantities.len(), 1000);
    // The pairs and the fields of the form, and the list, which grows a few times.
    assert!(allocations <= 12, "1000 numbers took {allocations} allocations");
}
