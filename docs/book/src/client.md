# Call an API with the generated client

The generated `Client` has one method per operation. Each method returns exactly the responses that the description declares. In this example we call the shop's catalog: we create a client, pass parameters, handle each answer, ask for CSV, send a conditional request and follow a link.
Here the shop runs in memory, so the client sends each request straight to its server.

## Run it

```console
{{#include generated/run/client.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/client.rs}}
```

## Create a client

A client needs three things:

- **The transport** sends the requests. [Plug in your HTTP library](adapters.md) lists your choices.
- **The base URL** is yours to set: a test server, a staging host or one of `ops::SERVERS`, each an `api::ServerUrl` whose `resolve` fills in the server variables.
- **The credentials** have one setter per security scheme in the description, such as `with_bearer` or `with_session`. Misspell a scheme and it doesn't compile.

When a browser, the HTTP client's cookie store or a transport layer sends a scheme's cookie, call `with_<scheme>_from_transport()` in place of `with_<scheme>(value)`. The client then sends no `Cookie` header of its own. [Run the client in the browser](browser.md) shows such a client.

`encode_request` and `decode_response` let a blocking HTTP client or a queue send a request with no async runtime. An operation with a streamed or file body has neither: its body is not bytes in memory. A token source is asked only by the async method, so `encode_request` fails on a credential that is a source.

## Pass parameters

`Params::new` accepts the path parameters in URL order, then the required body. It exists only when both are true:

- No two of them have the same Rust type, for the reason that [Build values of the generated types](types.md#new) gives.
- No query or header value is required.

Otherwise every value goes by name through the builder: `Params::builder().id(id).names(names)`. A description that makes another value of the same type required then fails to compile.

| Case | What the method accepts |
|---|---|
| Any operation | `Params` by value, or by reference to send the same value again |
| A builder | The builder once every required value is set; one with a field that can fail to parse needs `.build()?` first |
| `Params::new` of one value | That value itself: `client.get_product(id)` |
| No parameters and no body | Nothing: `client.stream_product_events()` |
| A union body | Also each of its branches |
| A streamed body | Also a `Vec` of its items |

## Handle the response

`into_result` makes the success the `Ok` value and every other declared answer the `Err` value, the operation's `ErrorResponse` enum. `?` turns that into `ClientError::ErrorResponse`. Its signature says what `Ok` contains.

A call returns `Err(api::ClientError)` when no declared response arrived:

{{#include generated/errors.md}}

`Decode`, `UnexpectedMediaType` and `UnexpectedStatus` contain the raw response body. `UnexpectedStatus` also keeps the response headers, such as `Retry-After`.

## Media types, conditions and links

- **Media type.** An operation that offers its success in several media types has a `media_type` field in `Params`. The client sends your choice first in `Accept` and the other declared types after it at a lower priority.
- **Condition.** An operation with an `If-None-Match` or `If-Modified-Since` parameter has a `NotModified` variant even when the description declares no `304`, because a server answers one to such a request on its own. A `304` to a request that sent no condition is `ClientError::UnexpectedStatus`.
- **Link.** A response's `links` entry becomes a function that builds the linked operation's `Params`. It accepts only what the link's expressions refer to: the request, the response body or the exchange.

Next: [sign in a command line tool with the device flow](client-oauth.md).
