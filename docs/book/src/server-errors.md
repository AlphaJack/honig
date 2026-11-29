# Errors

The server answers some requests without a handler: no route, an invalid body, missing credentials. An `Err` from a handler or a layer is answered in the same way. All of these answers go through one function of your `Api`, `error_response`, so your API has one error format.

## When you must write `error_response`

| Error bodies of the description | `error_response` |
|---|---|
| None | Default. Refusals go out as RFC 9457 `problem+json`. |
| Only `problem+json` and text bodies | Default. |
| Any other body, such as `{message}` | You write it. The crate doesn't compile without it. |

Honig fills an error body only where a standard defines the members: RFC 9457 `application/problem+json` and plain text. The same members under `application/json` count as "any other body".

## Write `error_response`

The catalog declares its own `Error` with a `message`:

```rust
{{#include ../../../examples/shop/src/lib.rs:error_response}}
```

`rejection.json(&body)` sends the body as `application/json`. Use a media type that the description declares: a strict client refuses any other.

## Return an error from a handler

Return `Err(api::ApiError)` to refuse a request. `with_body` sets a body of your own error type, encoded as JSON under the media type that you pass:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:with-body}}
```

> [!TIP]
> If the operation declares the response, return its variant, as the tutorial does with `Ok(Response::Forbidden(error))`. Keep `ApiError` for the failures that the operation doesn't declare.

## Return an error of your own code

`?` converts only two errors into `api::ApiError` by itself: the `api::BuildError` of a value that your handler built, and the error of a chunk or an item of a streamed body. Map every other error yourself, such as one of a database:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:own-error}}
```

> [!WARNING]
> The message of an `ApiError` goes out in the error body. Write a message for the client and send the cause to your log, as the example does.

## Change the default problem body

`rejection.problem()` returns the default body as a typed RFC 9457 `Problem`. Set a member and send it with `into_response()`.

The catalog declares an error body of its own. The [storefront](authentication.md#two-credentials-at-once) of the shop declares none, so this example comes from there. It sets `instance` to the request ID of the client:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:problem-instance}}
```

## Replace `error_response` for one server

The `error_response` option of a server replaces the function of the `Api` for that server alone. This server answers each refusal of its own as plain text. The typed errors of a handler go out unchanged:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:error-response}}
```

## Errors of layers

The error of a layer goes through `error_response` only when the layer is inside the server:

| Layer | Its error | What the client gets |
|---|---|---|
| An `operation_layer` of yours | An `ApiError` | The status of the `ApiError`, through `error_response`. |
| A generic tower layer as an `operation_layer`, such as `Timeout`, `LoadShed` or `ConcurrencyLimit` | Its own error | `503`, through `error_response`. |
| A layer outside the server that answers by itself | A response that the layer writes | That response as it is. Pass it through `errors()` to answer in the error schema. See [Layers](layers.md#add-layers-outside-the-server). |
| A layer outside the server that fails and writes no response | An error | Nothing until you map it. See [Map the errors of outer layers](recipe-outer-errors.md). |
