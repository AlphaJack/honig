//! How much memory the decoding of a multipart body needs beyond the body itself. A global allocator counts it. So the
//! number is exact and the same on every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::multipart_decode;
use honig::{Binary, Bytes};
use serde::Deserialize;

#[global_allocator]
static ALLOC: Counting = Counting;

#[derive(Deserialize)]
struct Upload {
    file: Binary,
}

/// The size of the file part.
const FILE: usize = 8 << 20;

#[test]
fn a_file_part_shares_the_bytes_of_the_body() {
    let mut body = b"--X\r\nContent-Disposition: form-data; name=\"file\"; filename=\"scan.bin\"\r\n\
        Content-Type: application/octet-stream\r\n\r\n"
        .to_vec();
    body.resize(body.len() + FILE, 7);
    body.extend_from_slice(b"\r\n--X--\r\n");
    let body = Bytes::from(body);
    let mark = counting::start();
    let upload: Upload = multipart_decode(None, "multipart/form-data; boundary=X", body).unwrap();
    let (_, peak) = mark.stop();
    assert_eq!(upload.file.bytes.len(), FILE);
    assert!(peak < 64 << 10, "decoding a part of {FILE} bytes took {peak} bytes more");
}
