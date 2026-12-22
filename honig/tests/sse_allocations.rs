//! How many allocations decoding events takes. A global allocator counts them. So the number is exact and the same on
//! every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::sse_decode;
use serde::Deserialize;

#[global_allocator]
static ALLOC: Counting = Counting;

#[derive(Deserialize)]
struct Tick {
    #[expect(dead_code, reason = "decoded, never read")]
    price: u64,
}

/// The events of the body.
const EVENTS: u64 = 100;

#[test]
fn an_event_of_one_data_line_decodes_without_a_map() {
    let body: String = (0..EVENTS).map(|n| format!("data: {{\"price\":{n}}}\n\n")).collect();
    let mark = counting::start();
    let ticks = sse_decode::<Tick, _>(Some(200), body.as_bytes()).unwrap();
    let (allocations, _) = mark.stop();
    assert_eq!(ticks.len(), 100);
    println!("{EVENTS} events: {allocations} allocations");
    // The list of items, which grows a few times.
    assert!(allocations <= 10, "{EVENTS} events took {allocations} allocations");
}

#[test]
fn an_event_of_a_number_decodes_without_a_map() {
    let body: String = (0..EVENTS).map(|n| format!("data: {n}\n\n")).collect();
    let mark = counting::start();
    let prices = sse_decode::<u64, _>(Some(200), body.as_bytes()).unwrap();
    let (allocations, _) = mark.stop();
    assert_eq!(prices, (0..EVENTS).collect::<Vec<_>>());
    println!("{EVENTS} numbers: {allocations} allocations");
    assert!(allocations <= 10, "{EVENTS} events took {allocations} allocations");
}
