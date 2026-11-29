# Errors

The server answers some requests without the response of a handler. Examples are a request with no route, an invalid body or missing credentials. An `Err` from a handler or from a layer is answered in the same way. Every such answer goes through the `error_response` function of your `Api`.

## When you must write `error_response`

Honig fills an error body only where a standard defines the members:

| Error body | What Honig fills |
|---|---|
| RFC 9457 `application/problem+json` | `type`, `title`, `status` and `detail` by their names in the RFC. A required `const` gets its value. |
| A text body | The detail. |

Honig knows no value for any other required member. So the description decides whether you write `error_response`:

| Error bodies of the description | `error_response` |
|---|---|
| None | Default. Refusals go out as RFC 9457 `problem+json`. |
| Only `problem+json` and text bodies | Default. |
| Any other body, such as `{message}` | You write it. The crate does not compile without it. |

A body with the members of the RFC under `application/json` counts as "any other body". The server fills by name only the media type that the RFC defines.

## Write `error_response`

The catalog declares its own `Error` with a `message`:

```rust
{{#include ../../../examples/shop/src/lib.rs:error_response}}
```

`rejection.json(&body)` sends the body as `application/json`, the media type that the description declares. A strict client refuses a media type that the description does not declare.

## Return an error from a handler

Return `Err(api::ApiError)` from a handler to refuse a request. `with_body` sets a body of your own error type on the `ApiError`. The body is encoded as JSON under the media type that you pass:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:with-body}}
```

## Return an error of your own code

A handler returns `api::ApiError` as its error. `?` converts only two errors into it by itself: the `api::BuildError` of a value that your handler built, and the error of a chunk or an item of a streamed body. Map every other error yourself, such as one of a database or of another service:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:own-error}}
```

Write a message for the client and send the cause to your log, because the message of an `ApiError` goes out in the error body.

## Change the default problem body

`rejection.problem()` returns the default body as a typed RFC 9457 `Problem`. Set a member and send it with `into_response()`. The catalog declares an error body of its own, so this example is another API whose description declares none. Its server sets `instance` to the request ID of the client:

```rust
{{#include ../../../tests/e2e/tests/v32_scopes.rs:problem-instance}}
```

`problem()` always goes out as `application/problem+json`.

## Replace `error_response` for one server

The `error_response` option of a server replaces the function of the `Api` for that server alone. This server answers each refusal of its own as plain text. The typed errors of a handler go out unchanged:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:error-response}}
```

## Errors of layers

An error of a layer reaches `error_response` only when the layer is inside the server:

| Layer | Its error | What the client gets |
|---|---|---|
| An `operation_layer` of yours | An `ApiError` | The status of the `ApiError`, through `error_response`. |
| A generic tower layer as an `operation_layer`, such as `Timeout`, `LoadShed` or `ConcurrencyLimit` | Its own error | `503`, through `error_response`. |
| A layer outside the server that answers by itself | A response that the layer writes | That response as it is. Pass it through `errors()` to answer in the error schema. See [Layers](layers.md#add-layers-outside-the-server). |
| A layer outside the server that fails and writes no response | An error | Nothing until you map it. See [Map the errors of outer layers](recipe-outer-errors.md). |
