//! How many allocations choosing a response type by `Accept` takes. A global allocator counts them. So the number is
//! exact and the same on every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::negotiate;

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn qualities_are_read_without_an_allocation() {
    let accept = "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,*/*;q=0.8";
    let mark = counting::start();
    let chosen = negotiate(Some(accept), &["application/json", "application/xml"]);
    let (allocations, _) = mark.stop();
    assert_eq!(chosen, Some(1));
    assert_eq!(allocations, 0);
}
