# Server

A server is your type that implements the generated `api::Api` trait. The trait has one method per operation. [Write the server](tutorial-server.md) shows a whole `Api`. This page explains what the server does around your handlers.

## Start the server

`api::Server::new(Catalog::default())` builds the server. Two methods serve it:

| Method | Result |
|---|---|
| `into_router()` | An axum `Router`. |
| `into_service()` | A tower `Service` for hyper and other servers. |

[Adapters](adapters.md) shows both. [Server options](server-options.md) lists the options of the server.

The server stores your `Api` in an `Arc` and shares it across requests without a clone. Code outside the server sometimes needs the same state, such as a WebSocket route or a background job. Pass an `Arc` and keep a clone of it, as in `api::Server::new(Arc::clone(&catalog))`.

## Answer a request

A handler returns a variant of the `Response` enum of its operation.

A `2XX` range or a `default` response contains a `status` field. The type of the field is an enum of its own, such as `DefaultStatus::Conflict`. The enum has the registered status codes that no other response of the operation declares. So a status that a client decodes as another variant does not compile.

`createProduct` declares `201`, `403` and a `default`. A handler answers `409` through the `default`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:default-status}}
```

## How the server processes a request

{{#include generated/server-steps.md}}

[Credentials in a layer](authentication.md#credentials-in-a-layer) explains `Passed` and `Secured`.

## Invalid requests

The server parses each value of a request into its type while it decodes. Each type is a [checked type](types-checked.md) or a type that accepts only what its keywords allow. So your handler receives only valid parameters.

The first invalid value stops the decoding. The server answers `400` with the violation and its JSON pointer:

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

This body is RFC 9457 `problem+json`. `errors` is the extension from the validation example of the RFC. Each entry has a `detail` and a JSON `pointer`. The pointer of a body value points into the request content. Every other pointer points into the request, such as `#/query/limit`.

A body whose `Content-Type` the operation does not declare gets `415`.

## Content negotiation

An operation can declare several media types for one response. The server answers in the type that the `Accept` header of the request prefers (RFC 9110 section 12.5.1). When `Accept` matches no declared type, the server answers `406`.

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

The server answers `304 Not Modified` to some `GET` and `HEAD` requests (RFC 9110 section 13). Two conditions must be true:

- The success response contains an `ETag` or a `Last-Modified`.
- The `If-None-Match` or `If-Modified-Since` of the request says that the client already has that version.

The `304` keeps the validators and the caching headers and drops the body. Your handler still runs.

In a handler that changes a resource, call `ctx.preconditions` first. The call compares `If-Match`, `If-Unmodified-Since` and `If-None-Match` with the current validators of the resource. On a mismatch it returns an error that answers `412`. The [photo upload](server-streams.md#receive-an-upload) calls it with the `ETag` of the photo that it replaces.

Pass `None` for a resource that does not exist yet. `If-None-Match: *` then lets a create through and `If-Match: *` refuses it.
