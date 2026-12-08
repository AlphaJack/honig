# Errors

The server answers some requests without a handler: no route, an invalid body, missing credentials. An `Err` from a handler or a layer is answered in the same way. All of these answers go through one function of your `Api`, `error_response`, so your API has one error format. In this example we send the same mistakes to both APIs of the shop: the internal one has its own `{message}` body, and the public one answers refusals as RFC 9457 problem details.

## Run it

```console
$ cargo run -p shop --example errors
cursor:    400 application/json
           {"message":"unknown cursor"}
method:    405 application/json (Allow: GET, POST, HEAD, OPTIONS)
           {"message":"Method Not Allowed"}
id:        400 application/problem+json
           {"type":"about:blank","title":"Bad Request","status":400,"detail":"/path/productId: is not a number in the range of `int64`","errors":[{"detail":"is not a number in the range of `int64`","pointer":"#/path/productId"}]}
method:    405 application/problem+json (Allow: GET, HEAD, OPTIONS)
           {"type":"about:blank","title":"Method Not Allowed","status":405}
missing:   404 application/json
           {"message":"no such product"}
```

## The program

```rust
{{#include ../../../examples/shop/examples/errors.rs}}
```

## The errors that the server answers

Each of these answers goes out before or without your handler:

| Status | When |
|---|---|
| `400` | A parameter or a value of the body is missing, does not decode or breaks a constraint. Or the body did not arrive. |
| `401` | No credential that the operation asks for is present, or a `verify_` method refused it. An `http` scheme adds `WWW-Authenticate`. |
| `403` | A credential passed but lacks a scope. |
| `404` | No operation has this path. |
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

## Decide whether to write `error_response`

| Error bodies of the description | `error_response` |
|---|---|
| None | Default. Refusals go out as RFC 9457 `problem+json`. |
| Only `problem+json` and text bodies | Default. |
| Any other body, such as `{message}` | You write it. The crate doesn't compile without it. |

Honig fills an error body only where a standard defines the members: RFC 9457 `application/problem+json` and plain text. The same members under `application/json` count as "any other body".

## Write `error_response`

The internal API declares its own `Error` with a `message`, so the tutorial [fills it](tutorial-server.md#fill-the-error-body) in `error_response`.

`rejection.json(&body)` sends the body as `application/json`. Use a media type that the description declares: a strict client refuses any other.

`rejection.reason` is the `honig::Reason` of the refusal, such as `NotFound`. `rejection.schema` is the `honig::ProblemSchema` of the error body, when the server can fill that body by the names of its properties.

## Return an error from a handler

Return `Err(api::ApiError)` to refuse a request, as the cursor of the internal API does. `ApiError::new` accepts the status and the body: a type of an error schema of your description. Each one implements `honig::ErrorBody`, so a plain text is no body. An API whose description declares no error schema has `api::Problem` instead: `api::ApiError::from(api::Problem::new(status, detail))` sends RFC 9457 problem details. The body goes out in the media type that the description declares for the operation and status, and `application/json` when it declares none. The span of the request records it as `error.detail`.

If the operation declares the response, return its variant, as the public API does with its `404`. Keep `ApiError` for the failures that the operation doesn't declare.

`?` converts any error of your own code, such as one of a database or a file, into a `500`. The client gets a fixed message and the span of the request records the cause. A value that your handler built and its schema refuses is also a `500`. The error of a chunk or an item of a streamed body keeps its own status.

## Change the default problem body

`rejection.problem()` returns the default body as a typed RFC 9457 `Problem`. Its `errors` member lists one `honig::ProblemError` per invalid value: a `pointer` into the request and a `detail`. Set a member and send it with `into_response()`. The public API sends the body of a handler's `ApiError` as it is, and sets `instance` to the trace ID of the request:

```rust
{{#include ../../../examples/shop/src/public.rs:problem-instance}}
```

`error_response` runs inside the span of the request. [`Rejection`](https://docs.rs/honig/latest/honig/struct.Rejection.html) says why it carries no other request header.

## Make every layer answer in the same format

A layer inside the server needs nothing: its errors already go through `error_response`. A layer outside the server answers on its own, so it needs your help. Find the layer in this table:

| Layer | Where it goes | How its failure gets your error format |
|---|---|---|
| A layer that needs the operation or the sender: a rate limit, a permission check, a signature | `operation_layer` | Return `Err(api::ApiError)` with the status. Nothing else to do. |
| A generic tower layer for the operations: `Timeout`, `LoadShed`, `ConcurrencyLimit` | `operation_layer` | Nothing to do. Its error becomes a `503`. |
| A layer that fails nothing: CORS, compression, a request ID, tracing | `Router::layer`, outside | Nothing to do. It wraps every answer of the server, also a `401` or a `404`. |
| A layer outside that writes its own answer: a fallback, a body limit, an IP guard | `Router::layer`, outside | Build the answer with `errors().response(status, detail)`. See [Layers](layers.md#add-layers-outside-the-server). |
| A layer outside that fails with an error and writes no answer: a timeout or a full queue around the whole server | `Router::layer`, outside | Catch the error with the `HandleErrorLayer` of axum and build the answer with `errors()`. See [Layers](layers.md#map-the-errors-of-outer-layers). |

Put CORS outside. An operation layer runs after routing and the credentials, so a `404` or a `401` would go out without the CORS headers, and a browser would hide the error from your web app.

[Layers](layers.md#build-the-router) shows layers inside and outside in one server.

Next: [layers](layers.md).
