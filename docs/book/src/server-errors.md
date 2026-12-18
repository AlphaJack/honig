# Give your API one error format

The server rejects some requests without a handler, such as one without a route or with an invalid body. These rejections and every `Err` of a handler or a layer go through one `Api` method of yours, `error_response`, so your API has one error format. In this example we send the same mistakes to both APIs of the shop: the internal one declares its own `{message}` body, and the public one declares RFC 9457 problem details.

## Run it

```console
{{#include generated/run/errors.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/errors.rs}}
```

`request` and `shown` come from the shop's [`demo`](server.md#the-program) module.

## The errors that the server answers

Each of these answers goes out before or without your handler:

| Status | Cause |
|---|---|
| `400` | The request target is not a path (`*` or the authority of a `CONNECT`); a parameter or a value of the body is missing, does not decode or breaks a constraint; or the body did not arrive |
| `401` | No credential that the operation asks for is present, or a `verify_` method rejected it; an `http` scheme adds `WWW-Authenticate` |
| `403` | A credential passed but lacks a scope |
| `404` | No operation has this path |
| `405` | The path exists but the method does not; `Allow` lists the methods |
| `406` | `Accept` matches no media type that the response declares |
| `412` | A handler called `req.context.preconditions` and a condition of the request, such as `If-Match`, was false |
| `413` | The body is larger than `max_body_bytes` |
| `415` | The `Content-Type` of the body is none that the operation declares |
| `426` | A request to the address of a WebSocket that is no handshake; `Upgrade: websocket` asks for one |
| `500` | A handler panicked, or its response could not be encoded |
| `501` | No operation declares the method of the request; or the `Api` lacks the method, with `server = { allow_unimplemented = true }` |
| `503` | A generic tower layer added with `operation_layer` failed, such as a timeout |

## Decide whether to write `error_response()`

| Error bodies in the description | `error_response()` | Rejection body |
|---|---|---|
| None, or RFC 9457 problem details | Optional | Honig's problem details |
| One JSON schema for every error response | Required: returns that type | Your body, with the status of the rejection |
| Several schemas, or another media type | Required: returns the `Response` | Your body |

The tutorial [fills it](tutorial-server.md#fill-the-error-body). [`RejectedRequest`](https://docs.rs/honig/latest/honig/struct.RejectedRequest.html) gives the rejection and the default body to copy members from.

## Return an error from a handler

If the operation declares the response, return its variant, as the public API does with its `NotFound`. A status under `default` is declared too: the internal API rejects an unknown cursor with its `Default` variant and `DefaultStatus::BAD_REQUEST`.

Return `Err(api::ApiError)` from code that several operations share, or from a layer, where no single `Response` fits. The public API's CSRF check does this for four operations. `ApiError::new` accepts the status and the body, one of your description's error schemas (an `api::ErrorBody`). An API whose description declares no error schema has `api::Problem` instead: `Problem::new` accepts the status and the detail, and `ApiError::from` turns it into an error that sends RFC 9457 problem details.

`?` converts any error of your own code, such as a database or file error, into a `500`. The client gets a fixed message and the request span records the cause.

## Change the default problem body

`rejection.problem()` returns the default body as a typed RFC 9457 `Problem`. Its `errors` member lists one `honig::ProblemError` per invalid value: a `pointer` into the request and a `detail`. Set a member and send it with `into_response()`. The public API sends a handler's `ApiError` body as it is, and sets `instance` to the request's trace ID:

```rust
{{#include ../../../examples/shop/src/public.rs:problem-instance}}
```

## Make every layer answer in the same format

A layer inside the server needs nothing: its errors already go through `error_response`. A layer outside the server answers on its own. [How the layers answer](layers.md#how-the-layers-answer) shows how each kind of layer gets your error format.

Next: [add a timeout, a rate limit and CORS](layers.md).
