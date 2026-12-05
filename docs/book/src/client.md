# Client

Call your API from Rust with the generated client.

The generated `Client` has one method per operation. Each method returns exactly the responses that the description declares. The examples call the catalog of the [tutorial](tutorial-server.md).

## Create a client

`ops::SERVERS` lists the servers of the description, each a `honig::ServerUrl`. Its `resolve` fills in the server variables and returns the base URL.

A client needs a transport and the credentials of the API:

```rust
{{#include ../../../examples/shop/tests/client.rs:new-client}}
```

Each example below is a function that accepts the client, like the commands of the [tutorial](tutorial-client.md). The generated `Client` already has one method per operation, so it needs no struct of yours around it.

- **The transport** sends the requests. [Adapters](adapters.md) lists your choices.
- **The base URL** is yours to set: a test server, a staging host or the server of the description.
- **The credentials** have one setter per security scheme of the description, such as `with_bearer` or `with_session`. Misspell a scheme and it doesn't compile.

### Without the async client

Each operation module has `encode_request`, which returns the `http::Request` that the client would send, and `decode_response`, which turns the whole `http::Response` into the typed response. A blocking HTTP client or a queue can send it with no async runtime:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:codec}}
```

An operation with a streamed or file body has neither: its body is not bytes in memory. A token source is asked only by the async method, so `encode_request` fails on a credential that is a source.

`ops::SERVERS` lists the `servers` of the description, and `resolve` fills the variables of a server URL:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:server-url}}
```

### Cookie sessions

When a browser, the cookie store of the HTTP client or a layer of the transport sends the cookie of a scheme, call `with_<scheme>_from_transport()` in place of `with_<scheme>(value)`. The client then sends no `Cookie` header of its own. The internal API has no such scheme. The [public API](authentication.md#two-credentials-at-once) of the shop does: its checkout needs the `session` cookie of the shopper and the CSRF token of the session.

```rust
{{#include ../../../examples/shop/browser.rs:cookie-from-transport}}
```

## Pass parameters

Each method accepts the `Params` struct of its operation. `Params` has one field per parameter and one for the body. A method of an operation without parameters and without a body accepts nothing: `client.stream_product_events()`.

`Params::new` accepts the required values in this order:

1. The path parameters, in the order of the URL.
2. The other required parameters.
3. The required body.

An operation without required values has `Params::new()` without arguments.

`Params::new()` leaves each optional parameter unset. Set the ones you need by their field. `listProducts` has two optional parameters. The function accepts the limit as its checked type: the caller parses the number where it enters the program, so the function returns only the error of the call:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:params}}
```

A method accepts `Params` by value or by reference. Pass a reference to keep the value, as this example does for its second attempt.

`Params::new` exists only when no two required values have the same Rust type, for the reason that [Types](types.md#new) gives.

## Handle the response

A method returns the `Response` enum of its operation. The [tutorial](tutorial-client.md#call-an-operation) matches on it.

When you only care about the success, `into_result` splits the response: the success becomes the `Ok` value, and every other response becomes an `api::ClientError`, the error of a call. So one `?` covers both. Deleting a product answers `204` or `404`:

```yaml
{{#include ../../../examples/shop/internal.yaml:delete}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:into-ok}}
```

The `Ok` value is what the operation declares:

| The operation declares | `Ok` value |
|---|---|
| One success with no body and no header | Nothing. |
| One success with a body | The body. |
| One success with one header | The header. |
| One success with a body and headers | A `Success` struct with the field `body` and one field per header, such as `etag`. |
| Several successes or a `2XX` range | The `Response` itself. |

The `Err` value is the `Error` of the operation: an enum of the answers that are no success, with their bodies. `?` turns it into `ClientError::ErrorResponse`. Match it to handle one answer:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:into-err}}
```

## Handle errors

A call returns `Err(api::ClientError)` when no declared response arrived. `?` on the `Error` of `into_result` returns `ErrorResponse` for a declared one that is no success:

{{#include generated/errors.md}}

`Decode`, `UnexpectedMedia` and `UnexpectedStatus` contain the raw body of the response.

## Choose the response media type

Some operations offer their success response in several media types. Their `Params` has a `media` field. The catalog exports its products as JSON or CSV:

```yaml
{{#include ../../../examples/shop/internal.yaml:media}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:media}}
```

The client sends your choice first in `Accept` and the other declared types after it at a lower priority.

## Send a conditional request

To fetch a product only if it changed, the operation must declare an `If-None-Match` header parameter:

```yaml
{{#include ../../../examples/shop/internal.yaml:not-modified}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:not-modified}}
```

A `304` arrives as `Response::NotModified` with the validators of the response. An operation with an `If-None-Match` or `If-Modified-Since` parameter has that variant even when the description declares no `304`, because a server answers one to such a request on its own. A `304` to a request that sent no condition is `ClientError::UnexpectedStatus`.

## Follow a link

A `links` entry of a response becomes a function that builds the parameters of the linked operation. A product links to its deletion:

```yaml
{{#include ../../../examples/shop/internal.yaml:links}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:links}}
```

The function accepts only what the expressions of the link refer to: the request, the response body or the exchange. This link refers only to the path of the request.

## Find more client tasks

- [Run the client in the browser](recipe-browser.md)
- [Send and receive a callback](recipe-callbacks.md)

Next: [streams on the client](client-streams.md).
