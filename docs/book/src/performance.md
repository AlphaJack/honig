# Performance

Make a Honig server or client faster.

## Turn on the `simd` feature

The `simd` feature decodes and encodes JSON with `sonic-rs`. `sonic-rs` selects its CPU instructions at compile time, so Honig uses it only where the build enables them: on aarch64 always, on x86_64 with AVX2 and PCLMULQDQ. Elsewhere, and on other targets such as wasm32, JSON stays on `serde_json`.

On x86_64, build with `RUSTFLAGS="-C target-cpu=native"` on the machine that runs the server, or with `RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+pclmulqdq"` for a binary that runs on any CPU with AVX2. aarch64 needs no flag.

> [!WARNING]
> A binary built with `target-cpu=native` stops with an illegal instruction on an older CPU. Target the oldest CPU that you deploy to.

UTF-8 checks, base64 and quoted-printable use SIMD regardless of that feature. They select their CPU instructions when the program starts.

## Serve the API without a router

The server routes each request itself, so a router in front of it routes each request twice. hyper serves the server's `Service` with no router, as [Serve with hyper and other servers](adapters.md#serve-with-hyper-and-other-servers) shows.

Each of these mounts costs a little more than the one before it:

1. hyper alone.
2. axum with the service and no router.
3. `Router::fallback_service`.
4. `Router::fallback_service` and `Router::layer`.

A layer on the service costs less than the same layer through `Router::layer`. A request that queries a database spends far longer there, so the mount stops showing.

This example serves both APIs of the shop with hyper alone. A `tower::service_fn` picks one by the prefix of the path and returns `futures_util::future::Either` of their `oneshot` calls. Each server accepts the path with its base path. Each core runs a `current_thread` runtime with a listener of its own on the same port (`SO_REUSEPORT`). A connection then stays on the thread that accepted it. No other thread picks up its work: a handler that runs long on the CPU delays every connection of its core. Keep the default multi-thread runtime when your handlers vary that much. Each runtime runs the accept loop of [Serve with hyper and other servers](adapters.md#serve-with-hyper-and-other-servers). That loop sets `TCP_NODELAY` on each connection, so the kernel sends a small response at once. Each listener keeps up to 4096 connections waiting for `accept`, so a burst of new connections waits instead of being refused; Linux lowers that number to `net.core.somaxconn`.

Three more settings bound the memory of each core:

- `max_blocking_threads(4)` caps the threads that `tokio::fs` and `spawn_blocking` start. Each runtime has its own pool of up to 512, and each thread keeps its own allocator cache, so under load the memory of the process climbs far above what it uses.
- `max_buf_size(16 * 1024)` caps the read buffer of each HTTP/1.1 connection, which hyper lets grow to about 400 KiB by default. A request whose head does not fit gets `431`.
- `set_write_timeout(Some(WRITE_TIMEOUT))` closes a connection whose write waits longer than `WRITE_TIMEOUT`, in HTTP/1.1 and HTTP/2. A client that stops receiving would otherwise keep its unsent answers and unread requests in memory for as long as it stays connected. `TimeoutStream` of the `tokio-io-timeout` crate sets it in the accept loop.

```rust
{{#include ../../../examples/shop/examples/hyper.rs:main}}
```

```console
{{#include generated/run/hyper.console}}
```

## Lower the gzip level

The `CompressionLayer` in [Compression](deploy.md#compression) compresses with gzip at level 6 by default. A lower level, such as `CompressionLayer::new().quality(CompressionLevel::Precise(4))`, spends less CPU on each response and sends a larger body. Pick the level by what your server runs short of: CPU or bandwidth.

## Give each `pattern` a `maxLength` and set a time limit

A `pattern` is matched by `corvus-regex-ecma262`, a backtracking engine that remembers where a match failed. Nested or overlapping quantifiers, such as `^(a+)+$` or `^\s*\w*\s*$`, run in linear time.

Two shapes still need polynomial or exponential time on a long value that almost matches: a backreference, such as `^(a+)+\1$`, and a repeat with an upper bound around a group that repeats, such as `^([a-z]+/?){3,200}$`. Without a limit, a client can send a value as long as `max_body_bytes` and keep your server busy with one request.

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

## Optimize the binary as one unit

Give the release profile `lto = "fat"` and `codegen-units = 1`. The compiler then optimizes the generated code together with Honig and the crates under it, across crate boundaries. The build lasts longer.

Next: [OpenAPI upgrades](upgrading.md).
