# See what the server answers for you

A server is your type that implements the generated `api::Api` trait, as [Write the server](tutorial-server.md) shows. In this example we send the server of the shop plain HTTP requests, some of them wrong, and print what it answers. Most answers never reach a handler: Honig gives them.

## Run it

```console
{{#include generated/run/server.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/server.rs}}
```

`request` and `shown` come from `demo`, the module of the shop that the examples share. Its `serve` runs a router on a free local port:

```rust
{{#include ../../../examples/shop/src/demo.rs}}
```

## Start the server

`api::Server::new(shop)` builds the server, and `into_service()` turns it into a tower `Service` for hyper, axum and other servers. [Adapters](adapters.md) shows how to serve it, and [Server options](server-options.md) lists its options. `handle` serves one request in the types of Honig, as the program does.

The server shares your `Api` across requests in an `Arc`. When code outside the server needs the same state, pass an `Arc` and keep a clone: `api::Server::new(Arc::clone(&shop))`.

## Follow a request through the server

```mermaid
flowchart TD
    request(["Request"]) --> outer["1: Outer layers"]
    outer --> routing["2: Routing"]
    routing --> credentials["3: Credentials: your verify_ methods"]
    credentials --> operation["4: Operation layers"]
    operation --> body["5: Body"]
    body --> decoding["6: Decoding and parsing"]
    decoding --> handler["7: Your handler"]
    handler --> response(["8: Response"])
    routing -. "404, 405" .-> rejection(["Rejection in your error schema"])
    credentials -. "401, 403" .-> rejection
    operation -. "ApiError" .-> rejection
    body -. "406, 413" .-> rejection
    decoding -. "400, 415" .-> rejection
    handler -. "ApiError, 500" .-> rejection
```

Your code runs in steps 3 and 7, and in the layers that you add. Everything else is Honig. [Request handling](request-handling.md#the-steps-of-a-request) describes each step.

Each rejection of the program has the body `{"message": ..}`, the shop's own error schema. [Errors on the server](server-errors.md) lists every status that the server answers on its own, and how it fills the body.

## Write a handler

Every handler receives one `req`, a `honig::HandlerRequest`. `req.params` holds the decoded parameters and body, and `req.security` what your `verify_` methods returned. `req.context` is the rest of the request: its headers, the client's address with `ctx.client_addr()`, and a value that a [layer](layers.md) attached with `ctx.extension::<T>()`. `ctx.preconditions` checks `If-Match` and its siblings against the current version, as the photo upload in [Files and streams](streams.md#the-server-side) does.

A handler returns a variant of its operation's `Response`. The variant of a `default` or `2XX` response has a `status` field, an `Undeclared` status such as `DefaultStatus::CONFLICT`. It accepts no status that the operation declares on its own, so a client never decodes your answer as another variant.

When the media types of one response have the same Rust type, the handler returns that type and the server picks the encoding. When they differ, as JSON and CSV do for the export, `Params` has a typed `media` field and the handler matches on it:

```rust
{{#include ../../../examples/shop/src/internal.rs:export}}
```

The server answers `304` to a `GET` or `HEAD` by itself when the success response has an `ETag` or a `Last-Modified` and the client already has that version. Your handler still runs and returns the response as always.

## Split a large server

Rust takes the methods of one trait in one `impl`. For an API with many operations, keep that `impl` short: each method forwards to a function in a module of its own.

Next: [authentication](authentication.md).
