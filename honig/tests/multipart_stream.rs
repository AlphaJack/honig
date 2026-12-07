//! How many allocations a multipart body that arrives in pieces takes beyond the same body in one piece. A global
//! allocator counts them. So the number is exact and the same on every machine. It is its own test binary because the
//! allocator is process-wide.

#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

use bench_support::counting::{self, Counting};
use futures_util::StreamExt;
use honig::{ByteStream, Bytes, ItemStream, block_on};
use serde_json::Value;

#[global_allocator]
static ALLOC: Counting = Counting;

/// The pieces that the body arrives in.
const PIECES: usize = 512;

/// Returns the allocations that decoding `pieces` as a streamed `multipart/mixed` body takes.
fn allocations(pieces: Vec<Bytes>) -> u64 {
    let body = ByteStream::chunks(futures_util::stream::iter(pieces.into_iter().map(Ok)), None);
    let mark = counting::start();
    let mut items = ItemStream::<Value>::multipart(Some(200), body, "multipart/mixed; boundary=b0und");
    while let Some(item) = block_on(items.next()) {
        item.unwrap();
    }
    mark.stop().0
}

#[test]
fn a_part_in_many_pieces_formats_no_delimiter_per_piece() {
    let text = "x".repeat(PIECES);
    let body = format!("--b0und\r\nContent-Type: text/plain\r\n\r\n{text}\r\n--b0und--\r\n");
    let whole = allocations(vec![Bytes::from(body.clone())]);
    let split = allocations(body.into_bytes().chunks(1).map(Bytes::copy_from_slice).collect());
    let extra = split - whole;
    println!("{PIECES} pieces: {extra} allocations more than one");
    assert!(extra < PIECES as u64 / 4, "{PIECES} pieces took {extra} allocations more than one");
}
