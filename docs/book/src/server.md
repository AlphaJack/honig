# Server

A Honig server is your type plus the generated `api::Api` trait. You implement one method per operation, and that's your part done. [Write the server](tutorial-server.md) shows a whole `Api`.

This page is about the other part: what the server does around your handlers, so you know what you can rely on.

## Start the server

`api::Server::new(Catalog::default())` builds the server. Two methods serve it:

| Method | Result |
|---|---|
| `into_router()` | An axum `Router`. |
| `into_service()` | A tower `Service` for hyper and other servers. |

[Adapters](adapters.md) shows both. [Server options](server-options.md) lists the options of the server.

The server stores your `Api` in an `Arc` and shares it across requests. Does code outside the server need the same state, such as a WebSocket route or a background job? Pass an `Arc` and keep a clone: `api::Server::new(Arc::clone(&catalog))`.

## Answer a request

A handler returns a variant of the `Response` enum of its operation. One variant per declared response, as you saw in the tutorial.

What about a `2XX` range or a `default` response, which cover many statuses? Their variant has a `status` field, and its type is an enum of its own, such as `DefaultStatus::Conflict`. That enum leaves out the statuses that the operation declares as responses of their own. So you can't send a status that a client would decode as another variant.

`createProduct` declares `201`, `403` and a `default`. Here a handler answers `409` through the `default`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:default-status}}
```

## How the server processes a request

Here's the path of a request, from the socket to your handler and back:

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

{{#include generated/server-steps.md}}

[Credentials in a layer](authentication.md#credentials-in-a-layer) explains `Passed` and `Secured`.

## Invalid requests

Your handler receives only valid parameters. That's a promise. The server parses each value of a request into its type while it decodes, and each type accepts only what its keywords allow. See [Checked types](types-checked.md).

The first invalid value stops the decoding. The server answers `400` and says what is wrong and where:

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

Does your description declare its own error schema? Then you decide what this body looks like. See [Errors](server-errors.md).

## Content negotiation

An operation can declare several media types for one response. The server answers in the type that the `Accept` header of the request prefers. When `Accept` matches no declared type, the server answers `406`.

How much of this do you see in your handler? It depends on the Rust types:

| The media types contain | Your handler |
|---|---|
| The same Rust type | Returns that type. The server selects the encoding. |
| Different Rust types | Receives the choice as a typed `media` field of `Params`. |

The catalog exports its products as JSON or as CSV. The two bodies have different Rust types, so the handler matches on `params.media`:

```yaml
{{#include ../../../examples/shop/openapi.yaml:media}}
```

```rust
{{#include ../../../examples/shop/src/lib.rs:export}}
```

## Conditional requests

Clients cache. When a client already has the current version, the server answers `304 Not Modified` to a `GET` or `HEAD` for you. Two conditions must be true:

- The success response contains an `ETag` or a `Last-Modified`.
- The `If-None-Match` or `If-Modified-Since` of the request says that the client already has that version.

The `304` keeps the validators and the caching headers and drops the body. Your handler still runs. You only return the response with its `ETag`, as always.

Writes are different: there you decide. In a handler that changes a resource, call `ctx.preconditions` first. The call compares `If-Match`, `If-Unmodified-Since` and `If-None-Match` with the current validators of the resource. On a mismatch it returns an error that answers `412`. The [photo upload](server-streams.md#receive-an-upload) calls it with the `ETag` of the photo that it replaces.

Pass `None` for a resource that doesn't exist yet. `If-None-Match: *` then lets a create through and `If-Match: *` refuses it.
