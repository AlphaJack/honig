# Performance

Make a Honig server or client faster. Five choices affect its speed.

## Turn on `simd` for large bodies

The `simd` feature speeds up large bodies. Small bodies see no difference, and without it your build is lighter.

With `simd`, a body that fails to decode is decoded again by `serde_json`. So an error still points to the invalid field.

`simd` turns on `sonic-rs` for JSON. It runs on x86_64 and aarch64 only, and selects its CPU instructions at compile time. Other targets, such as wasm32, use `serde_json`.

UTF-8 checks, base64 and quoted-printable use SIMD with or without `simd`. They select their CPU instructions when the program starts.

A plain x86_64 build of `sonic-rs` uses SSE2, which every x86_64 CPU has. `RUSTFLAGS="-C target-cpu=native"` adds AVX2. aarch64 needs no flag.

> [!WARNING]
> A binary built with `target-cpu=native` stops with an illegal instruction on a CPU without AVX2. Target the oldest CPU that you deploy to.

## Pick a memory allocator

Each request allocates: its decoded body, its response and the future that serves it. Rust uses the allocator of the system unless your binary installs another with `#[global_allocator]`. Candidates:

| Crate | Allocator |
|---|---|
| `mimalloc` | mimalloc |
| `tikv-jemallocator` | jemalloc |
| `snmalloc-rs` | snmalloc |

On small requests with a database query or none, mimalloc cut the CPU time of each request by 3 to 9% and jemalloc by 2 to 6%. Measure your own load: the gain depends on the system allocator and on how much each request allocates.

## Serve the API without a router

`into_service` returns a tower `Service` that hyper serves as it is, through `hyper_util::service::TowerToHyperService`. The server routes the request itself, so a router in front of it routes each request twice.

On small requests the router of axum added about half a microsecond, 5% of the CPU time of a request. The same service under axum without a router added a tenth of one. A request that queries a database spends tens of microseconds there, so the router stops showing.

To serve several APIs from one accept loop, wrap them in a `tower::service_fn` that picks one by the prefix of the path and returns `futures_util::future::Either` of their `oneshot` calls. Each server accepts the path with its base path.

Without axum, your accept loop does what `axum::serve` does:

- Stop on a signal and let open requests finish.
- Retry after an error of `accept`, such as too many open files, instead of stopping.
- Insert a `honig::ClientAddr` from a layer of yours, because the feature `axum` reads the address of the client from axum's `ConnectInfo`.

## Know the cost of tracing

The span of each request and the subscriber that records it cost a fixed amount per request. It shows on small requests only.

## Give each `pattern` a `maxLength`

A `pattern` is matched by `regress`, a backtracking engine with no guarantee of linear time.

A pattern with nested or overlapping quantifiers, such as `^(a+)+$` or `^\s*\w*\s*$`, needs polynomial or exponential time on a long value that almost matches. Without a limit, a client can send a value as long as `max_body_bytes` and keep your server busy with one request.

Give each such pattern a `maxLength`. The server refuses a value past its `maxLength` before the pattern runs.

Next: [the generated module](generated-module.md).
