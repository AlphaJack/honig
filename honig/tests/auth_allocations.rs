//! How many allocations checking the credentials of a request takes. A global allocator counts them. So the number is
//! exact and the same on every machine. It is its own test binary because the allocator is process-wide.

use bench_support::counting::{self, Counting};
use honig::__private::{Requirement, Scheme, check_auth};

#[global_allocator]
static ALLOC: Counting = Counting;

/// A bearer token: the query plays no part in it.
static BEARER: &[&[Requirement]] = &[&[(Scheme::Bearer("token"), &[])]];

#[test]
fn a_query_is_not_parsed_for_a_scheme_outside_it() {
    let mut headers = http::HeaderMap::new();
    headers.insert(http::header::AUTHORIZATION, http::HeaderValue::from_static("Bearer t0k3n"));
    let query = "page=2&size=10&sort=price&order=desc&color=red&brand=acme&stock=in&ship=fast";
    let allocations = |query: &str| {
        let mark = counting::start();
        assert!(check_auth(&headers, query, BEARER).is_some());
        mark.stop().0
    };
    let (with, without) = (allocations(query), allocations(""));
    assert_eq!(with, without, "a query of 8 pairs took {} allocations more", with.saturating_sub(without));
}
