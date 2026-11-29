# Errors

The server answers some requests without a handler: no route, an invalid body, missing credentials. An `Err` from a handler or a layer is answered in the same way. All of these answers go through one function of your `Api`, `error_response`, so your API has one error format.

## What the server answers by itself

Each of these answers goes out before or without your handler. All of them go through `error_response`, so they have the error format of your description:

| Status | When |
|---|---|
| `400` | A parameter or a value of the body is missing, does not decode or breaks a constraint. Or the body did not arrive. |
| `401` | No credential that the operation asks for is present, or a `verify_` method refused it. An `http` scheme adds `WWW-Authenticate`. |
| `403` | A credential passed but lacks a scope. |
| `404` | No operation has this path. Under `into_router` see [the server as the fallback](adapters.md#serve-with-axum). |
| `405` | The path exists but the method does not. `Allow` lists the methods. |
| `406` | `Accept` matches no media type that the response declares. |
| `412` | A handler called `ctx.preconditions` and a condition of the request, such as `If-Match`, did not hold. |
| `413` | The body is larger than `max_body_bytes`. |
| `415` | The `Content-Type` of the body is none that the operation declares. |
| `500` | A handler panicked, or its response could not be encoded. |
| `501` | The `Api` lacks the method, with `server = { allow_unimplemented = true }`. |
| `503` | A generic tower layer added with `operation_layer` failed, such as a timeout. |
| Any | A handler or an operation layer of yours returned `Err(api::ApiError)` with that status. |

Three answers have no body, so there is nothing to format: `204` to an `OPTIONS` of a path that declares none, `304 Not Modified` and `416 Range Not Satisfiable`.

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

Return `Err(api::ApiError)` to refuse a request. `with_body` sets a body of your own error type, encoded as JSON. It goes out in the media type that the description declares for the operation and status, the one that `Accept` prefers of several, and `application/json` when it declares none:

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

The `error_response` option of a server replaces the function of the `Api` for that server alone. This server answers each refusal of its own as plain text with `rejection.text`. A body that a handler set goes out unchanged:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:error-response}}
```

## Make every layer answer in the same format

A layer inside the server needs nothing: its errors already go through `error_response`. A layer outside the server answers on its own, so it needs your help. Find the layer in this table:

| Layer | Where it goes | How its failure gets your error format |
|---|---|---|
| A layer that needs the operation or the sender: a rate limit, a permission check, a signature | `operation_layer` | Return `Err(api::ApiError)` with the status. Nothing else to do. |
| A generic tower layer for the operations: `Timeout`, `LoadShed`, `ConcurrencyLimit` | `operation_layer` | Nothing to do. Its error becomes a `503`. |
| A layer that fails nothing: CORS, compression, a request ID, tracing | `Router::layer`, outside | Nothing to do. It wraps every answer of the server, also a `401` or a `404`. |
| A layer outside that writes its own answer: a fallback, a body limit, an IP guard | `Router::layer`, outside | Build the answer with `errors().response(status, detail)`. See [Layers](layers.md#add-layers-outside-the-server). |
| A layer outside that fails with an error and writes no answer: a timeout or a full queue around the whole server | `Router::layer`, outside | Catch the error with the `HandleErrorLayer` of axum and build the answer with `errors()`. See [Map the errors of outer layers](recipe-outer-errors.md). |

Put CORS outside. An operation layer runs after routing and the credentials, so a `404` or a `401` would go out without the CORS headers, and a browser would hide the error from your web app.

[Order a middleware stack](recipe-stack.md) shows layers inside and outside in one server.
