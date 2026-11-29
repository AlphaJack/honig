# Client

Calling an API by hand means building URLs, encoding parameters and guessing what comes back. The generated `Client` does all of that for you. It has one method per operation, and each method tells you exactly which responses to expect.

The examples of this page call the catalog of the [tutorial](tutorial-server.md). Each section shows the part of `openapi.yaml` that it uses.

## Create a client

A client needs a transport and the credentials of the API. Our examples keep the client in a struct, as you would in an application that adds methods of its own:

```rust
{{#include ../../../examples/shop/tests/client.rs:new-client}}
```

Each example below is a method of this `Shop` and calls the generated client as `self.client`.

Three things to know:

- **The transport** sends the requests. [Adapters](adapters.md) lists your choices.
- **The base URL** is yours to set: a test server, a staging host or the server of the description.
- **The credentials** have one setter per security scheme of the description, such as `with_api_key` or `with_bearer_auth`. Misspell a scheme and it doesn't compile.

Want the URL from the description? `api::client::SERVERS` lists its `servers`, and `resolve` fills the variables of a server URL:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:server-url}}
```

### Cookie sessions

Is the API key of a scheme in a cookie, and does a browser or a cookie store already manage that cookie? Then pass `honig::CookieJar` in place of a value. The client sends no `Cookie` header of its own and leaves the cookie to them. The catalog has no such scheme. The [storefront](authentication.md#two-credentials-at-once) of the shop does: its checkout needs the key of the app and the `session` cookie of the shopper.

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:cookie-jar}}
```

## Pass parameters

Each method accepts the `Params` struct of its operation. `Params` has one field per parameter and one for the body.

For the required values there's `Params::new`. It accepts them in this order:

1. The path parameters, in the order of the URL.
2. The other required parameters.
3. The required body.

An operation without required values has `Params::new()` without arguments.

For the optional values use the builder. It sets each value by its name. `listProducts` has two optional parameters:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:params}}
```

Did you notice `&params`? A method accepts `Params` by value or by reference. Pass a reference when you want to keep the value, as this example does for its second attempt. JSON, XML, form and multipart bodies are encoded from the reference without a copy.

> [!NOTE]
> `Params::new` exists only when no two required values have the same Rust type. That way a reordered description can never swap two of your arguments silently. Where `new` doesn't exist, the builder sets each value by its name.

## Handle the response

A method returns the `Response` enum of its operation, with one variant per response that the description declares. You saw the `match` in the [tutorial](tutorial-client.md#call-an-operation).

Often you only care about the success, though. `into_result` splits the response for you: the success becomes the `Ok` value, and every other response becomes an `Err` that `?` turns into any error type. Deleting a product answers `204` or `404`:

```yaml
{{#include ../../../examples/shop/openapi.yaml:delete}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:into-ok}}
```

What's in the `Ok` value? Just what the operation declares, and nothing to unwrap:

| The operation declares | `Ok` value |
|---|---|
| One success with no body and no header | Nothing. |
| One success with a body | The body. |
| One success with one header | The header. |
| One success with a body and headers | A `Success` struct with the field `body` and one field per header, such as `e_tag`. |
| Several successes or a `2XX` range | The `Response` itself. |

The `Err` value is the whole response in a `Box`. Its body stays typed, so you can still look inside.

## Handle errors

A call returns `Err(api::ClientError)` when no declared response arrived. The variant tells you what went wrong:

{{#include generated/errors.md}}

`Decode`, `UnexpectedMedia` and `UnexpectedStatus` contain the raw body of the response, which helps a lot when you debug.

## Choose the response media type

Some operations offer their success response in several media types. Their `Params` has a `media` field, and you pick. The catalog exports its products as JSON or CSV:

```yaml
{{#include ../../../examples/shop/openapi.yaml:media}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:media}}
```

The client sends your choice first in `Accept` and the other declared types after it at a lower priority. So a server that can't produce your choice can still answer with a type that the client decodes.

## Send a conditional request

Do you already have a copy of a product? Ask for it only if it changed. The operation must declare an `If-None-Match` header parameter:

```yaml
{{#include ../../../examples/shop/openapi.yaml:not-modified}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:not-modified}}
```

This operation declares no `304` response, so a `304` arrives as `Err(api::ClientError::NotModified)`. The error contains the headers of the response.

## Follow a link

A `links` entry of a response says "from here you can call that operation". Honig turns it into a typed struct that fills the parameters of the linked operation for you. A product links to its deletion:

```yaml
{{#include ../../../examples/shop/openapi.yaml:links}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:links}}
```

`new` accepts the request and the JSON body of the response, because the expression of a link can refer to either. This link refers only to the path of the request.

## Find the URL of a callback

The URL of a callback comes from the request that declares it. The catalog notifies the URL in the `notify` parameter when a client adds a product. `product_created_url` returns that URL:

```yaml
{{#include ../../../examples/shop/openapi.yaml:callback}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:callback}}
```

`api::Exchange` contains what an expression can refer to beyond the parameters: the URL, the method and the response. This expression needs none of them, so the default is enough. [Send and receive a callback](recipe-callbacks.md) shows the whole round trip.

## Run in the browser

The same client runs in the browser. It compiles for `wasm32-unknown-unknown` and sends through `fetch`:

1. Add `gloo-net` for wasm32 only, and turn on the `gloo-net` feature of `honig`:

   ```sh
   cargo add gloo-net -F http --target 'cfg(target_arch = "wasm32")'
   cargo add honig -F gloo-net
   ```

2. Set `server = false` in the module table.
3. Build the client on `honig::browser::GlooTransport::new("/api")?`.
4. For a session cookie, set the scheme to `honig::CookieJar`. A browser refuses a `Cookie` header that code sets. For another origin also call `.prepare(|r| r.credentials(web_sys::RequestCredentials::Include))` on the transport.

One catch: futures on wasm32 are not `Send`. If you write a transport service of your own, put `+ honig::MaybeSend` and not `+ Send` on its futures. It then compiles for both targets.
