//! The common string `format` checks allocate nothing when the value passes. A global allocator counts the
//! allocations. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::{InstanceLocation, check_format};

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn a_common_format_allocates_nothing() {
    let mut out = Vec::new();
    for (format, value) in [
        ("email", "joe.bloggs@example.com"),
        ("email", "Joe+tag@Mail.Example-1.COM"),
        ("hostname", "api.eu-west-1.example.com"),
        ("hostname", "localhost"),
        ("idn-hostname", "api.example.com"),
        ("date-time", "2026-11-12T10:28:00.123Z"),
        ("date-time", "2026-11-12t10:28:00+01:00"),
        ("time", "23:59:60Z"),
        ("ipv4", "192.168.0.1"),
        ("ipv4-cidr", "10.0.0.0/8"),
        ("duration", "P1Y2M3DT4H5M6S"),
        ("duration", "p2w"),
        ("http-date", "Sun, 06 Nov 1994 08:49:37 GMT"),
        ("http-date", "Sunday, 06-Nov-94 08:49:37 GMT"),
        ("http-date", "Sun Nov  6 08:49:37 1994"),
    ] {
        let mark = counting::start();
        check_format(&mut out, &InstanceLocation::Root, value, format);
        assert_eq!(mark.stop().0, 0, "{format}: {value}");
    }
    assert!(out.is_empty(), "{out:?}");
}
