# Give your API one error format

The server refuses some requests without a handler, such as one without a route or with an invalid body. These refusals and every `Err` of a handler or a layer go through one `Api` method of yours, `error_response`, so your API has one error format. In this example we send the same mistakes to both APIs of the shop: the internal one has its own `{message}` body, and the public one answers refusals as RFC 9457 problem details.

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

| Status | When |
|---|---|
| `400` | A parameter or a value of the body is missing, does not decode or breaks a constraint. Or the body did not arrive. |
| `401` | No credential that the operation asks for is present, or a `verify_` method refused it. An `http` scheme adds `WWW-Authenticate`. |
| `403` | A credential passed but lacks a scope. |
| `404` | No operation has this path. |
| `405` | The path exists but the method does not. `Allow` lists the methods. |
| `406` | `Accept` matches no media type that the response declares. |
| `412` | A handler called `req.context.preconditions` and a condition of the request, such as `If-Match`, did not hold. |
| `413` | The body is larger than `max_body_bytes`. |
| `415` | The `Content-Type` of the body is none that the operation declares. |
| `500` | A handler panicked, or its response could not be encoded. |
| `501` | The `Api` lacks the method, with `server = { allow_unimplemented = true }`. |
| `503` | A generic tower layer added with `operation_layer` failed, such as a timeout. |
| Any | A handler or an operation layer of yours returned `Err(api::ApiError)` with that status. |

## Decide whether to write `error_response`

| Error bodies of the description | `error_response` |
|---|---|
| None | Default. Refusals go out as RFC 9457 `problem+json`. |
| `problem+json` bodies that accept that problem | Default. |
| Any other body, such as `{message}`, a text body or a `problem+json` with members of its own | You write it. The crate doesn't compile without it. |

The default body is always the same: `type` (`about:blank`), `title` (the reason phrase), `status`, `detail`, and `errors` for an invalid value. A `problem+json` schema accepts it when it requires no other member, declares no `errors` of its own, and, under a status that covers `400`, accepts members that it does not declare.

## Write `error_response`

The internal API declares its own `Error` with a `message`, so the tutorial [fills it](tutorial-server.md#fill-the-error-body) in `error_response`.

`rejection.json` sends a body in the JSON media type that the operation declares for the status. [`honig::RejectedRequest`](https://docs.rs/honig/latest/honig/struct.RejectedRequest.html) also gives the refusal's `honig::Rejection`, the operation, and `problem()`: the default body, to copy members from.

## Return an error from a handler

Return `Err(api::ApiError)` to refuse a request, as the internal API's cursor does. `ApiError::new` accepts the status and the body, one of your description's error schemas (a `honig::ErrorBody`). An API whose description declares no error schema has `api::Problem` instead: `Problem::new` accepts the status and the detail, and `ApiError::from` turns it into an error that sends RFC 9457 problem details.

If the operation declares the response, return its variant, as the public API does with its `404`. Keep `ApiError` for the failures that the operation doesn't declare.

`?` converts any error of your own code, such as a database or file error, into a `500`. The client gets a fixed message and the request span records the cause.

## Change the default problem body

`rejection.problem()` returns the default body as a typed RFC 9457 `Problem`. Its `errors` member lists one `honig::ProblemError` per invalid value: a `pointer` into the request and a `detail`. Set a member and send it with `into_response()`. The public API sends a handler's `ApiError` body as it is, and sets `instance` to the request's trace ID:

```rust
{{#include ../../../examples/shop/src/public.rs:problem-instance}}
```

## Make every layer answer in the same format

A layer inside the server needs nothing: its errors already go through `error_response`. A layer outside the server answers on its own. [Layers](layers.md#how-the-layers-answer) shows how each kind of layer gets your error format.

Put CORS outside. An operation layer runs after routing and the credentials, so a `404` or a `401` would go out without the CORS headers, and a browser would hide the error from your web app.

Next: [layers](layers.md).
