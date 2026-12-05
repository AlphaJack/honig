# Server

Run the server and control what it does around your handlers.

A server is your type that implements the generated `api::Api` trait, as [Write the server](tutorial-server.md) shows. This page is about what the server does around your handlers.

## Start the server

`api::Server::new(Catalog::default())` builds the server. One method serves it:

| Method | Result |
|---|---|
| `into_service()` | A tower `Service` for hyper and other servers. |

[Adapters](adapters.md) shows how to serve it with axum and with hyper. [Server options](server-options.md) lists the options of the server.

The server shares your `Api` across requests in an `Arc`. When code outside the server needs the same state, pass an `Arc` and keep a clone: `api::Server::new(Arc::clone(&catalog))`.

## Answer a request

A handler returns a variant of the `Response` enum of its operation. The variant of a `2XX` range or a `default` response has a `status` field. Its type is an enum of its own, such as `DefaultStatus::Conflict`, without the statuses that the operation declares as responses of their own. So you can't send a status that a client would decode as another variant.

`createProduct` declares `201`, `403` and a `default`. Here a handler answers `409` through the `default`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:default-status}}
```

## Read what a handler receives

Every handler receives one `req`, a [`HandlerRequest`](https://docs.rs/honig/latest/honig/struct.HandlerRequest.html) that the generated `operations::<op>::Request` aliases. `req.params` holds the decoded parameters and body, and `req.ctx` the rest. For an operation with `security`, `req.security` holds what your `verify_` methods returned for the sender ([Authentication](authentication.md#read-the-credential-in-a-handler)). A handler names only the parts that it reads.

| Member of `req.ctx` | What it is | See |
|---|---|---|
| `ctx.operation` | The operation as a variant of `ops::Operation` | [Names](names.md#operations) |
| `ctx.method()`, `ctx.path()`, `ctx.headers()` | The method, the path with its query string and the headers as received | |
| `ctx.extension::<T>()` | A value that the framework or a layer attached, such as a session | [Layers](layers.md) |
| `ctx.peer()` | The address of the client | [Find the client behind a proxy](layers.md#find-the-client-behind-a-proxy) |
| `ctx.preconditions(..)` | Checks `If-Match` and its siblings against the current version | [Conditional requests](#answer-a-conditional-request) |

## Split a large server

Rust takes the methods of one trait in one `impl`. For an API with many operations, keep that `impl` short: each method forwards to a function in the module of its part of the API, and each module is a file of its own:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/split.rs:split}}
```

Honig generates one trait, not one per tag: a tag labels an operation loosely, and an operation may have several or none.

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

Your code runs in steps 3 and 7, and in the layers that you add. Everything else is Honig.

[Request handling](request-handling.md#the-steps-of-a-request) describes each step.

## Know which requests the server refuses

Your handler receives only valid parameters: the server parses each value into its [checked type](types-checked.md) while it decodes. The first invalid value stops the decoding, and the server answers `400`:

```json
{
  "title": "Bad Request",
  "status": 400,
  "detail": "/body/name: at least 2 characters required, found 1",
  "errors": [
    {
      "detail": "at least 2 characters required, found 1",
      "pointer": "#/name"
    }
  ]
}
```

This body is RFC 9457 `problem+json`, the default error format. Each entry of `errors` has a `detail` and a JSON `pointer`. The pointer of a body value points into the request content. Every other pointer points into the request, such as `#/query/limit`.

A body whose `Content-Type` the operation doesn't declare gets `415`.

When your description declares its own error schema, [you write this body](server-errors.md).

## Answer in a media type that the client accepts

An operation can declare several media types for one response. The server answers in the type that the `Accept` header of the request prefers. When `Accept` matches no declared type, the server answers `406`.

| The media types contain | Your handler |
|---|---|
| The same Rust type | Returns that type. The server selects the encoding. |
| Different Rust types | Receives the choice as a typed `media` field of `Params`. |

The catalog exports its products as JSON or as CSV. The two bodies have different Rust types, so the handler matches on `req.params.media`:

```yaml
{{#include ../../../examples/shop/internal.yaml:media}}
```

```rust
{{#include ../../../examples/shop/src/internal.rs:export}}
```

`csv` is a function of the shop that writes one row per product:

```rust
{{#include ../../../examples/shop/src/internal.rs:csv}}
```

## Answer a conditional request

The server answers `304 Not Modified` to a `GET` or `HEAD` by itself when both of these are true:

- The success response contains an `ETag` or a `Last-Modified`.
- The `If-None-Match` or `If-Modified-Since` of the request says that the client already has that version.

Your handler still runs and returns the response with its `ETag` as always.

In a handler that changes a resource, call [`req.ctx.preconditions`](https://docs.rs/honig/latest/honig/struct.Context.html#method.preconditions) first. On a mismatch it returns an error that answers `412`. The [photo upload](server-streams.md#receive-an-upload) calls it with the `ETag` of the photo that it replaces.

Next: [authentication](authentication.md).
