# Errors

Not every answer comes from a handler. A request with no route, an invalid body or missing credentials never reaches one, and the server answers on its own. An `Err` from a handler or from a layer is answered in the same way.

All of these answers go through one function of your `Api`: `error_response`. So your API has one error format, whoever refuses the request.

## When you must write `error_response`

Do you have to write it? That depends on the error bodies of your description:

| Error bodies of the description | `error_response` |
|---|---|
| None | Default. Refusals go out as RFC 9457 `problem+json`. |
| Only `problem+json` and text bodies | Default. |
| Any other body, such as `{message}` | You write it. The crate doesn't compile without it. |

Why the difference? Honig fills an error body only where a standard defines the members. For RFC 9457 `application/problem+json` it fills `type`, `title`, `status` and `detail`. For a text body it writes the detail. For a schema of your own it can't know which member is which, so it asks you.

A body with the members of the RFC under `application/json` counts as "any other body". Only the media type that the RFC defines is filled by name.

## Write `error_response`

The catalog declares its own `Error` with a `message`. Its `error_response` is one line:

```rust
{{#include ../../../examples/shop/src/lib.rs:error_response}}
```

`rejection.json(&body)` sends the body as `application/json`, the media type that the description declares. Stick to a declared media type: a strict client refuses any other.

## Return an error from a handler

To refuse a request in a handler, return `Err(api::ApiError)`. With `with_body` the error carries a body of your own error type, encoded as JSON under the media type that you pass:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:with-body}}
```

> [!TIP]
> If the operation declares the response, return its variant, as the tutorial does with `Ok(Response::Forbidden(error))`. Keep `ApiError` for the failures that the operation doesn't declare.

## Return an error of your own code

Your handlers call databases and other services, and those fail with their own errors. `?` converts only two errors into `api::ApiError` by itself: the `api::BuildError` of a value that your handler built, and the error of a chunk or an item of a streamed body. Map every other error yourself:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:own-error}}
```

> [!WARNING]
> The message of an `ApiError` goes out in the error body. Write a message for the client and send the cause to your log, as the example does. Never pass a database error straight through.

## Change the default problem body

Happy with `problem+json` but want one more member? `rejection.problem()` returns the default body as a typed RFC 9457 `Problem`. Set a member and send it with `into_response()`.

The catalog declares an error body of its own. The [storefront](authentication.md#two-credentials-at-once) of the shop declares none, so this example comes from there. It sets `instance` to the request ID of the client:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:problem-instance}}
```

`problem()` always goes out as `application/problem+json`.

## Replace `error_response` for one server

Do you run the same `Api` in two servers with different error formats? The `error_response` option of a server replaces the function of the `Api` for that server alone. This server answers each refusal of its own as plain text. The typed errors of a handler go out unchanged:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:error-response}}
```

## Errors of layers

Does the error of a layer go through `error_response` too? Only when the layer is inside the server:

| Layer | Its error | What the client gets |
|---|---|---|
| An `operation_layer` of yours | An `ApiError` | The status of the `ApiError`, through `error_response`. |
| A generic tower layer as an `operation_layer`, such as `Timeout`, `LoadShed` or `ConcurrencyLimit` | Its own error | `503`, through `error_response`. |
| A layer outside the server that answers by itself | A response that the layer writes | That response as it is. Pass it through `errors()` to answer in the error schema. See [Layers](layers.md#add-layers-outside-the-server). |
| A layer outside the server that fails and writes no response | An error | Nothing until you map it. See [Map the errors of outer layers](recipe-outer-errors.md). |
