# Server

A server is your type that implements the generated `api::Api` trait, as [Write the server](tutorial-server.md) shows. In this example we send the server of the shop plain HTTP requests, some of them wrong, and print what it answers. Most answers never reach a handler: Honig gives them.

## Run it

```console
$ cargo run --package shop --example server
created:   201 {"id":0,"kind":"jar","name":"Acacia honey"}
invalid:   400 {"message":"/body/sku: does not match `^[A-Z]{3}-[0-9]{4}$`"}
xml:       415 {"message":"Content-Type `application/xml` is not one of: application/json"}
csv:       200 id,kind,name | 0,jar,"Acacia honey"
pdf:       406 {"message":"`Accept` matches none of: application/json, text/csv"}
again:     304
nowhere:   404 {"message":"Not Found"}
anonymous: 401 {"message":"Unauthorized"}
```

## The program

```rust
{{#include ../../../examples/shop/examples/server.rs}}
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
    routing -. "404, 405" .-> refusal(["Refusal in your error schema"])
    credentials -. "401, 403" .-> refusal
    operation -. "ApiError" .-> refusal
    body -. "413" .-> refusal
    decoding -. "400, 415" .-> refusal
```

Your code runs in steps 3 and 7, and in the layers that you add. Everything else is Honig. [Request handling](request-handling.md#the-steps-of-a-request) describes each step.

The program shows each refusal:

| Answer | Why |
|---|---|
| `400` | A value doesn't parse into its [checked type](types-checked.md). The first invalid value stops the decoding, and the message points at it. |
| `415` | The operation doesn't declare the `Content-Type` of the body. |
| `406` | `Accept` matches no media type that the response declares. |
| `404`, `401` | The path is not in the description, or the request has no credentials that a `verify_` method accepts. |

The shop declares its own error schema, so its refusals are `{"message": ..}`. Without one, the body is RFC 9457 `problem+json`: each entry of its `errors` has a `detail` and a JSON `pointer`. [Errors on the server](server-errors.md) shows how to write your own.

## Write a handler

Every handler receives one `req`, a `HandlerRequest` that `operations::<op>::Request` aliases. `req.params` contains the decoded parameters and body, and `req.ctx` the rest. For an operation with `security`, `req.security` is what your `verify_` methods returned for the sender. A handler refers only to the parts that it uses.

| Member of `req.ctx` | What it is |
|---|---|
| `ctx.operation` | The operation as a variant of `ops::Operation` |
| `ctx.method()`, `ctx.path()`, `ctx.headers()` | The method, the path with its query string and the headers as received |
| `ctx.extension::<T>()` | A value that the framework or a [layer](layers.md) attached, such as a session |
| `ctx.peer()` | The address of the client |
| `ctx.preconditions(..)` | Checks `If-Match` and its siblings against the current version. On a mismatch it returns an error that answers `412`. |

A handler returns a variant of the `Response` enum of its operation. The variant of a `2XX` range or a `default` response has a `status` field, such as `DefaultStatus::Conflict`. Its enum leaves out the statuses that the operation declares as responses of their own, so you can't send a status that a client would decode as another variant.

When the media types of one response have the same Rust type, the handler returns that type and the server picks the encoding. When they differ, as JSON and CSV do for the export, `Params` has a typed `media` field and the handler matches on it:

```rust
{{#include ../../../examples/shop/src/internal.rs:export}}
```

The server answers `304` to a `GET` or `HEAD` by itself when the success response has an `ETag` or a `Last-Modified` and the client already has that version. Your handler still runs and returns the response as always.

## Split a large server

Rust takes the methods of one trait in one `impl`. For an API with many operations, keep that `impl` short: each method forwards to a function in a module of its own. Honig generates one trait, not one per tag: a tag labels an operation loosely, and an operation may have several or none.

Next: [authentication](authentication.md).
