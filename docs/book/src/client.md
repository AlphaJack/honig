# Client

The generated `Client` has one method per operation. Each method returns exactly the responses that the description declares. In this example we call the catalog of the shop: we create a client, pass parameters, handle each answer, ask for CSV, send a conditional request and follow a link. The shop runs in memory, so the client sends each request straight to its server.

## Run it

```console
$ cargo run --package shop --example client
described: https://shop.example.com/api/internal/v1
page:      Acacia honey (next: 1)
product:   Acacia honey (ETag "0")
again:     304 Not Modified
csv:       id,kind,name | 0,jar,"Acacia honey" | 1,jar,"Clover honey"
deleted:   product 0
again:     404 no such product
encoded:   GET https://shop.example/v1/products
```

## The program

```rust
{{#include ../../../examples/shop/examples/client.rs}}
```

## Create a client

A client needs three things:

- **The transport** sends the requests. [Adapters](adapters.md) lists your choices.
- **The base URL** is yours to set: a test server, a staging host or one of `ops::SERVERS`, each a `honig::ServerUrl` whose `resolve` fills in the server variables.
- **The credentials** have one setter per security scheme of the description, such as `with_bearer` or `with_session`. Misspell a scheme and it doesn't compile.

When a browser, the cookie store of the HTTP client or a layer of the transport sends the cookie of a scheme, call `with_<scheme>_from_transport()` in place of `with_<scheme>(value)`. The client then sends no `Cookie` header of its own. [Run the client in the browser](recipe-browser.md) shows such a client.

`encode_request` and `decode_response` let a blocking HTTP client or a queue send a request with no async runtime. An operation with a streamed or file body has neither: its body is not bytes in memory. A token source is asked only by the async method, so `encode_request` fails on a credential that is a source.

## Pass parameters

`Params::new` accepts the required values in this order:

1. The path parameters, in the order of the URL.
2. The other required parameters.
3. The required body.

It exists only when no two required values have the same Rust type, for the reason that [Types](types.md#new) gives. A method of an operation without parameters and without a body accepts nothing: `client.stream_product_events()`. A method accepts `Params` by value or by reference: pass a reference to send the same value again.

## Handle the response

`into_result` makes the success the `Ok` value and every other declared answer the `Err` value, the `Error` enum of the operation. `?` turns that into `ClientError::ErrorResponse`. The `Ok` value is what the operation declares:

| The operation declares | `Ok` value |
|---|---|
| One success with no body and no header | Nothing. |
| One success with a body | The body. |
| One success with one header | The header. |
| One success with a body and headers | A `Success` struct with the field `body` and one field per header, such as `etag`. |
| Several successes or a `2XX` range | The `Response` itself. |

A call returns `Err(api::ClientError)` when no declared response arrived:

{{#include generated/errors.md}}

`Decode`, `UnexpectedMedia` and `UnexpectedStatus` contain the raw body of the response.

## Media types, conditions and links

- **Media type.** An operation that offers its success in several media types has a `media` field in `Params`. The client sends your choice first in `Accept` and the other declared types after it at a lower priority.
- **Condition.** An operation with an `If-None-Match` or `If-Modified-Since` parameter has a `NotModified` variant even when the description declares no `304`, because a server answers one to such a request on its own. A `304` to a request that sent no condition is `ClientError::UnexpectedStatus`.
- **Link.** A `links` entry of a response becomes a function that builds the `Params` of the linked operation. It accepts only what the expressions of the link refer to: the request, the response body or the exchange.

Next: [OAuth2 on the client](client-oauth.md).
