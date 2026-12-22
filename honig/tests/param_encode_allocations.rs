//! How many allocations encoding a parameter or a text body takes. A global allocator counts them. So the number is exact and
//! the same on every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::{Serialization, Style, encode_path, encode_query, percent_encode, text_encode_as};

#[global_allocator]
static ALLOC: Counting = Counting;

/// The items of the list.
const SKUS: [&str; 8] = ["gold", "silver", "bronze", "iron", "copper", "tin", "lead", "zinc"];

/// Returns the allocations that `encode` takes.
fn allocations(encode: impl FnOnce()) -> u64 {
    let mark = counting::start();
    encode();
    mark.stop().0
}

#[test]
fn a_list_is_written_into_one_string() {
    let enc = |style| Serialization { style, explode: false, allow_reserved: false };
    let path = allocations(|| drop(encode_path("sku", &SKUS, enc(Style::Label)).unwrap()));
    let mut out = Vec::with_capacity(1);
    let query = allocations(|| encode_query(&mut out, "sku", &SKUS, enc(Style::Form)).unwrap());
    println!("8 items: path {path} allocations, query {query}");
    // The `Value` of the list with a string per item, then the text, which grows a few times.
    assert!(path <= 13 && query <= 15, "8 items: path {path} allocations, query {query}");
}

#[test]
fn a_text_body_is_copied_once() {
    let text = allocations(|| drop(text_encode_as("gold").unwrap()));
    assert_eq!(text, 1);
}

#[test]
fn an_escaped_text_grows_once() {
    let text = "gold & silver ".repeat(16);
    let escaped = allocations(|| drop(percent_encode(&text, false)));
    assert!(escaped <= 2, "{escaped} allocations");
}
