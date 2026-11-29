# Performance

You don't need to tune anything to get started. When speed starts to matter, four choices make a difference. Each one matters only in some situations, and this page tells you when.

## Use mimalloc

Decoding a JSON body allocates every string and every `Vec` in it. With the system allocator, allocation is the largest cost after parsing. So a faster allocator is the cheapest win you can get.

Run `cargo add mimalloc`, then declare it in your `main.rs`:

```rust
{{#include ../../../examples/shop/src/main.rs:allocator}}
```

The shop of the tutorial does exactly this.

## Turn on `simd` for large bodies

Do you move large bodies? The `simd` feature speeds them up. Small bodies see no difference, and without `simd` your build is lighter.

With `simd`, a body that fails to decode is decoded again by `serde_json`. So an error still points to the invalid field.

The libraries of `simd` select their CPU instructions differently:

| Library | Targets | Instructions selected |
|---|---|---|
| `sonic-rs` (JSON) | x86_64 and aarch64 only. Other targets, such as wasm32, use `serde_json`. | At compile time. |
| `simdutf8` and `base64-simd` | Also the targets without `sonic-rs`. On wasm32 they use SIMD when you build with `-C target-feature=+simd128`. | When the program starts. |

A plain x86_64 build of `sonic-rs` uses SSE2, which every x86_64 CPU has. `RUSTFLAGS="-C target-cpu=native"` adds AVX2. aarch64 needs no flag.

> [!WARNING]
> A binary built with `target-cpu=native` stops with an illegal instruction on a CPU without AVX2. Target the oldest CPU that you deploy to.

## Know the cost of tracing

The span and the log line of the `tracing` feature cost a fixed amount per request. You'll see that cost on small requests. On large requests it disappears in the noise.

## Give each `pattern` a `maxLength`

This one is about safety as much as speed. A `pattern` is matched by `regress`, a backtracking engine with no guarantee of linear time.

A pattern with nested or overlapping quantifiers, such as `^(a+)+$` or `^\s*\w*\s*$`, needs polynomial or exponential time on a long value that almost matches. Without a limit, a client can send a value as long as `max_body_bytes` and keep your server busy with one request.

The fix is one line in your description: give each such pattern a `maxLength`. The server refuses a value past its `maxLength` before the pattern runs.
