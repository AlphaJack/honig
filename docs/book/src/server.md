# Write a handler

A handler is one method of the generated `api::Api` trait, as [Write the server](tutorial-server.md) shows. It runs only for a request that passed every check, so the server answers the rest without it. In this example we send the server of the shop plain HTTP requests, some of them wrong, and print what it answers.

## Run it

```console
{{#include generated/run/server.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/server.rs}}
```

`handle` serves one request in the types of Honig. `request` and `shown` come from `demo`, the module of the shop that the examples share. Its `serve` runs a router on a free local port:

<details>
<summary>The <code>demo</code> module</summary>

```rust
{{#include ../../../examples/shop/src/demo.rs}}
```

</details>

## What the server answers for you

Only the `201`, the CSV and the `204` of the photo come from a handler. The `304` is the server's own, from the `ETag` that the handler set. Each rejection has the body `{"message": ..}`, the shop's own error schema. [Errors on the server](server-errors.md) lists every status that the server answers on its own, and [Request handling](request-handling.md#the-steps-of-a-request) the steps that a request passes before your handler.

## The parts of a handler

Every handler receives one `req`, a `honig::HandlerRequest` that each operation names `ops::x::Request`. `req.params` holds the decoded parameters and body, and `req.security` what your `verify_` methods returned. `req.context` is the rest of the request: its headers, the client's address with `ctx.client_addr()`, and a value that a [layer](layers.md) attached with `ctx.extension::<T>()`. `ctx.preconditions` checks `If-Match` and its siblings against the current version, as the photo upload in [Files and streams](streams.md#the-server-side) does.

A handler returns a variant of its operation's `Response`. The variant of a `default` or `2XX` response has a `status` field, an `Undeclared` status such as `DefaultStatus::CONFLICT`. It accepts no status that the operation declares on its own, so a client never decodes your answer as another variant.

When the media types of one response have the same Rust type, the handler returns that type and the server picks the encoding. When they differ, as JSON and CSV do for the export, `Params` has a typed `media_type` field and the handler matches on it:

```rust
{{#include ../../../examples/shop/src/internal.rs:export}}
```

The server answers `304` to a `GET` or `HEAD` by itself when the success response has an `ETag` or a `Last-Modified` and the client already has that version. Your handler still runs and returns the response as always.

## Split a large server

Rust takes the methods of one trait in one `impl`. For an API with many operations, keep that `impl` short: each method forwards to a function in a module of its own.

Next: [authentication](authentication.md).
