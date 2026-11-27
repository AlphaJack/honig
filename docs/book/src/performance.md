# Performance

Four choices affect the speed of a Honig server or client. Each section says when the choice matters. The last section shows how to measure.

## Use mimalloc

Decoding a JSON body allocates every string and every `Vec` in it. With the system allocator, allocation is the largest cost after parsing.

Add `mimalloc = "0.1"` to `[dependencies]`. Then declare it in `main.rs` with `#[global_allocator] static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;`.

## Turn on `simd` for large bodies

The `simd` feature speeds up large bodies. Small bodies see no difference. Without `simd` the build is lighter: JSON goes through `serde_json` and base64 through the scalar engine of the `base64` crate. `memchr` stays in both cases.

With `simd`, a body that fails to decode is decoded again by `serde_json`. So an error still points to the invalid field.

The libraries of `simd` select their CPU instructions differently:

| Library | Targets | Instructions selected |
|---|---|---|
| `sonic-rs` (JSON) | x86_64 and aarch64 only. Other targets, such as wasm32, use `serde_json`. | At compile time. |
| `simdutf8` and `base64-simd` | Also the targets without `sonic-rs`. On wasm32 they use SIMD when you build with `-C target-feature=+simd128`. | When the program starts. |

A plain x86_64 build of `sonic-rs` uses SSE2, which every x86_64 CPU has. `RUSTFLAGS="-C target-cpu=native"` adds AVX2. Such a binary stops with an illegal instruction on a CPU without AVX2. So target the oldest CPU that you deploy to. aarch64 needs no flag.

## Know the cost of tracing

The span and the log line of the `tracing` feature cost a fixed amount per request. The cost is visible on small requests and negligible on large requests.

## Give each `pattern` a `maxLength`

`pattern` validation runs on `regress`, the ECMA-262 engine that JSON Schema asks for. The engine backtracks. At a dead end it goes back and tries the other ways to match.

A pattern with nested or overlapping quantifiers, such as `^(a+)+$` or `^\s*\w*\s*$`, needs polynomial or exponential time on a long value that almost matches. One validation of a short value is cheap. A large array of fields with a pattern adds up.

The server refuses a value past its `maxLength` before the pattern runs. So give each pattern that can backtrack a `maxLength`. Without it a client can send a value as long as `max_body_bytes` allows and keep the server busy with one request.

## Run the benches

`cargo bench -p honig --all-features` times Honig from 256 B to 16 MiB.

CI also counts instructions under Valgrind with `--bench scaling`. It fails when a path costs more than n^1.3.

Compare these two runs to see what SIMD gives:

- `--bench simd --features multipart`
- `--bench simd --features multipart,simd`
