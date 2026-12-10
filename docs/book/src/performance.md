# Performance

Make a Honig server or client faster.

## Turn on the `simd` feature

The `simd` feature turns on `sonic-rs` for JSON. It runs on x86_64 and aarch64 only, and selects its CPU instructions at compile time. Other targets, such as wasm32, use `serde_json`.

It changes JSON bodies only:

| Body | Small | 8 KiB and more |
|---|---|---|
| Encoded (responses of a server, requests of a client) | Faster | Faster |
| Decoded (requests of a server, responses of a client) | No change | Faster |

JSON Lines, JSON text sequences, forms and JSON in parameters keep their speed. The cost is more crates to build and a larger binary.

UTF-8 checks, base64 and quoted-printable use SIMD regardless of that feature. They select their CPU instructions when the program starts.

A plain x86_64 build of `sonic-rs` uses SSE2, which every x86_64 CPU has. `RUSTFLAGS="-C target-cpu=native"` adds AVX2. aarch64 needs no flag.

> [!WARNING]
> A binary built with `target-cpu=native` stops with an illegal instruction on a CPU without AVX2. Target the oldest CPU that you deploy to.

## Serve the API without a router

The server routes each request itself, so a router in front of it routes each request twice. hyper serves the server's `Service` with no router, as [Adapters](adapters.md#serve-with-hyper-and-other-servers) shows.

Each of these mounts costs a little more than the one before it:

1. hyper alone.
2. axum with the service and no router.
3. `Router::fallback_service`.
4. `Router::fallback_service` and `Router::layer`.

A layer on the service costs less than the same layer through `Router::layer`. A request that queries a database spends far longer there, so the mount stops showing.

This example serves both APIs of the shop with hyper alone. A `tower::service_fn` picks one by the prefix of the path and returns `futures_util::future::Either` of their `oneshot` calls. Each server accepts the path with its base path. Each core runs a `current_thread` runtime with a listener of its own on the same port (`SO_REUSEPORT`). A connection then stays on the thread that accepted it. No other thread takes over its work: a handler that runs long on the CPU delays every connection of its core. Keep the default multi-thread runtime when your handlers vary that much. Each runtime runs the accept loop of [Serve with hyper](adapters.md#serve-with-hyper-and-other-servers):

```rust
{{#include ../../../examples/shop/examples/hyper.rs:main}}
```

```console
{{#include generated/run/hyper.console}}
```

## Give each `pattern` a `maxLength` and set a time limit

A `pattern` is matched by `corvus-regex-ecma262`, a backtracking engine that remembers where a match failed. Nested or overlapping quantifiers, such as `^(a+)+$` or `^\s*\w*\s*$`, take linear time.

Two shapes still take polynomial or exponential time on a long value that almost matches: a backreference, such as `^(a+)+\1$`, and a repeat with an upper bound around a group that repeats, such as `^([a-z]+/?){3,200}$`. Without a limit, a client can send a value as long as `max_body_bytes` and keep your server busy with one request.

Give each such pattern a `maxLength`. The server rejects a value past its `maxLength` before the pattern runs.

A value within its `maxLength` can still be slow with these shapes. When a client you do not trust sends text that such a pattern checks, also set [`Server::max_pattern_time`](https://docs.rs/honig/latest/honig/struct.Server.html#method.max_pattern_time). A match that runs longer rejects its value with `400`.

## Pick a better memory allocator

Each request allocates: its decoded body, its response and the future that serves it.
Rust uses the allocator of the system unless your binary installs another with `#[global_allocator]`:

| Crate | Allocator |
|---|---|
| `mimalloc` | mimalloc |
| `tikv-jemallocator` | jemalloc |
| `snmalloc-rs` | snmalloc |

Each of them can serve many small allocations faster than the system's allocator, most of all on musl, whose own allocator is slow.
Measure your own load, as the gain depends on how much each request allocates.

Next: [OpenAPI upgrades](upgrading.md).
