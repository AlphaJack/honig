# Client

The generated `Client` has one method per operation of the description. The examples of this page call the catalog of the [tutorial](tutorial-server.md). Each section shows the part of `openapi.yaml` that it uses.

## Create a client

A client needs a transport and the credentials of the API. The examples of this page keep the client in a struct, as an application does that adds methods of its own:

```rust
{{#include ../../../examples/shop/tests/client.rs:new-client}}
```

Each example is a method of this `Shop` and calls the generated client as `self.client`.

The transport sends the requests. [Adapters](adapters.md) lists the transports.

The base URL is yours to set: a test server, a staging host or the server of the description. `api::client::SERVERS` lists the `servers` of the description. `resolve` fills the variables of a server URL:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:server-url}}
```

Each security scheme of the description has a setter with its name, such as `with_api_key` or `with_bearer_auth`. A misspelt scheme is a compile error.

A scheme whose API key is in a cookie accepts `honig::CookieJar` in place of a value. The client then sends no `Cookie` header of its own, because the browser or the cookie store of your HTTP client sends the cookie. The catalog has no such scheme, so this example is another API with the schemes `key` and `session`:

```rust
{{#include ../../../tests/e2e/tests/v32_security.rs:cookie-jar}}
```

## Pass parameters

Each method accepts the `Params` struct of its operation. `Params` has one field per parameter and one for the body.

`Params::new` accepts the required values in this order:

1. The path parameters, in the order of the URL.
2. The other required parameters.
3. The required body.

`Params::new` exists only when no two of these values have the same Rust type. An alias counts as the type behind it. So a reordered description cannot swap two arguments silently. A swap is a type error. Where `new` does not exist, the builder of `Params` sets each value by its name.

An operation without required values has `Params::new()` without arguments.

`listProducts` has two optional parameters. The builder sets them by name:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:params}}
```

A method accepts `Params` by value or by reference. Pass `&params` to keep the value for a retry. JSON, XML, form and multipart bodies are encoded from the reference without a copy.

## Handle the response

A method returns the `Response` enum of its operation. The enum has one variant per response that the description declares. A declared error response such as `404` is `Ok` from the call, because the description declares it.

`into_result` splits the response. The success becomes the `Ok` value. Every other response becomes an `Err` that `?` turns into any error type. Deleting a product answers `204` or `404`:

```yaml
{{#include ../../../examples/shop/openapi.yaml:delete}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:into-ok}}
```

The `Ok` value depends on what the operation declares:

| The operation declares | `Ok` value |
|---|---|
| One success with no body and no header | Nothing. |
| One success with a body | The body. |
| One success with one header | The header. |
| One success with a body and headers | A `Success` struct with the field `body` and one field per header, such as `e_tag`. |
| Several successes or a `2XX` range | The `Response` itself. |

A field of `Success` keeps its name when the description adds or reorders headers.

The `Err` value is the whole response in a `Box`. Its body stays typed.

## Handle errors

A call returns `Err(api::ClientError)` when no declared response arrived:

{{#include generated/errors.md}}

`Decode`, `UnexpectedMedia` and `UnexpectedStatus` contain the raw body of the response.

## Choose the response media type

Some operations declare several media types for their success response. Their `Params` has a `media` field. The client sends the chosen type first in `Accept` and the other types after it at `q=0.9`. A server whose answer depends on the resource can then send a type that the client decodes. It does not need to answer `406`.

The catalog exports its products as JSON or CSV:

```yaml
{{#include ../../../examples/shop/openapi.yaml:media}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:media}}
```

## Send a conditional request

A client can ask for a product only when its copy is stale. The operation must declare an `If-None-Match` header parameter:

```yaml
{{#include ../../../examples/shop/openapi.yaml:not-modified}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:not-modified}}
```

When the operation declares no `304` response, a `304` is `Err(api::ClientError::NotModified)`. The error contains the headers of the response.

## Follow a link

A `links` entry of a response becomes a typed struct. The struct fills the parameters of the linked operation. A product links to its deletion:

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

`api::Exchange` contains what an expression can refer to beyond the parameters: the URL, the method and the response. This expression needs none of them, so the default is enough.

## Run in the browser

The client compiles for `wasm32-unknown-unknown` and sends through the `fetch` of the browser:

1. Depend on `gloo-net` with its `http` feature for wasm32 only, and turn on the `gloo-net` feature of `honig`. Native builds then skip the library. The adapter compiles on wasm32 only.

   ```sh
   cargo add gloo-net -F http --target 'cfg(target_arch = "wasm32")'
   cargo add honig -F gloo-net
   ```

2. Set `server = false` in the module table.
3. Build the client on `honig::browser::GlooTransport::new("/api")?`.
4. For a session cookie, set the scheme to `honig::CookieJar`. A browser refuses a `Cookie` header that code sets. For another origin also call `.prepare(|r| r.credentials(web_sys::RequestCredentials::Include))` on the transport.

Futures on wasm32 are not `Send`. In a transport service of your own, write `+ honig::MaybeSend` and not `+ Send` on the futures. The service then compiles for both targets.
