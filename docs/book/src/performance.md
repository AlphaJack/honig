# Performance

Make a Honig server or client faster.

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

Measured on a small server, as CPU time per request on its endpoint that allocates most:

- **glibc:** snmalloc, jemalloc and mimalloc each cut about 20%. tcmalloc does no better than glibc.
- **musl:** its own allocator costs about 4 times as much. jemalloc and mimalloc cut about 75%. snmalloc does not link on static musl.
- **macOS:** each of them cuts up to 10%.

The `mimalloc` crate builds mimalloc v3, which trailed v2 on each system. Pin v2 with `features = ["v2"]`. Measure your own load: the gain depends on how much each request allocates.

## Serve the API without a router

`into_service` returns a tower `Service` that hyper serves as it is, through `hyper_util::service::TowerToHyperService`. The server routes the request itself, so a router in front of it routes each request twice.

Each mount costs a little more than the one before it. Measured as CPU time per small request:

| Mount | More than hyper |
|---|---|
| hyper | None |
| axum, the service without a router | About 1% |
| `Router::fallback_service` | About 4% |
| `Router::fallback_service` and `Router::layer` | About 5% |

A layer on the service costs less than the same layer through `Router::layer`. A request that queries a database spends tens of microseconds there, so the mount stops showing.

This example serves both APIs of the shop with hyper alone. A `tower::service_fn` picks one by the prefix of the path and returns `futures_util::future::Either` of their `oneshot` calls. Each server accepts the path with its base path. Each core runs a `current_thread` runtime with a listener of its own on the same port (`SO_REUSEPORT`), and each runtime builds one `http1::Builder` for all its connections. On a small server the runtimes per core served about 30% more requests per second than one runtime with a thread per core, and the shared builder about 5% more than a builder per connection:

```rust
{{#include ../../../examples/shop/examples/hyper.rs}}
```

```console
{{#include generated/run/hyper.console}}
```

Without axum, your accept loop does what `axum::serve` does:

- Stop on a signal and let open requests finish.
- Retry after an error of `accept`, such as too many open files, instead of stopping.
- Insert a `honig::ClientAddr` from a layer of yours, because the feature `axum` reads the address of the client from axum's `ConnectInfo`.

## Know the cost of tracing

The span of each request and the subscriber that records it cost a fixed amount per request. It shows on small requests only.

## Give each `pattern` a `maxLength`

A `pattern` is matched by `corvus-regex-ecma262`, a backtracking engine that remembers where a match failed. Nested or overlapping quantifiers, such as `^(a+)+$` or `^\s*\w*\s*$`, take linear time.

Two shapes still take polynomial or exponential time on a long value that almost matches: a backreference, such as `^(a+)+\1$`, and a repeat with an upper bound around a group that repeats, such as `^([a-z]+/?){3,200}$`. Without a limit, a client can send a value as long as `max_body_bytes` and keep your server busy with one request.

Give each such pattern a `maxLength`. The server refuses a value past its `maxLength` before the pattern runs.

A short value can still take seconds: `^(a+)+\1$` takes about 17 seconds on 30 characters. When a client you do not trust sends text that such a pattern checks, also set [`Server::max_pattern_time`](https://docs.rs/honig/latest/honig/struct.Server.html#method.max_pattern_time). A match that runs longer refuses its value with `400`.

Next: [the generated module](generated-module.md).
