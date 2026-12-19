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

| Status | Rustdoc |
|---|---|
| `400` | [`Rejection::InvalidTarget`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.InvalidTarget), [`Rejection::InvalidHost`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.InvalidHost), [`Rejection::Invalid`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.Invalid), [`Rejection::Decode`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.Decode), [`Rejection::Unreadable`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.Unreadable) |
| `401` | [`Rejection::Unauthorized`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.Unauthorized) |
| `403` | [`Granted`](https://docs.rs/honig/latest/honig/struct.Granted.html), [`Rejection::CrossOrigin`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.CrossOrigin) |
| `404` | [`Rejection::NotFound`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.NotFound) |
| `405` | [`Rejection::MethodNotAllowed`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.MethodNotAllowed) |
| `406` | [`Rejection::NotAcceptable`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.NotAcceptable) |
| `412` | [`Context::preconditions`](https://docs.rs/honig/latest/honig/struct.Context.html#method.preconditions) |
| `413` | [`Rejection::PayloadTooLarge`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.PayloadTooLarge) |
| `415` | [`Rejection::UnsupportedMediaType`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.UnsupportedMediaType), [`Rejection::UnsupportedEncoding`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.UnsupportedEncoding) |
| `426` | [`Rejection::UpgradeRequired`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.UpgradeRequired) |
| `500` | [`Rejection::Encode`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.Encode), [a handler that panics](observability.md#the-span-of-a-request) |
| `501` | [`Rejection::NotImplemented`](https://docs.rs/honig/latest/honig/enum.Rejection.html#variant.NotImplemented), an `Api` method left out with `allow_unimplemented` |
| `503` | [`Server`](https://docs.rs/honig/latest/honig/struct.Server.html) |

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

[`RejectedRequest::problem`](https://docs.rs/honig/latest/honig/struct.RejectedRequest.html#method.problem) returns the default body: a `Problem` with one `ProblemError` per invalid value. The public API sends a handler's `ApiError` body as it is, and sets `instance` to the request's trace ID:

```rust
{{#include ../../../examples/shop/src/public.rs:problem-instance}}
```

## Make every layer answer in the same format

A layer inside the server needs nothing: its errors already go through `error_response`. A layer outside the server answers on its own. [How the layers answer](layers.md#how-the-layers-answer) shows how each kind of layer gets your error format.

Next: [add a timeout, a rate limit and CORS](layers.md).
