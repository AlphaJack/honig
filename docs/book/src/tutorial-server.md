# Write the server

In this tutorial we walk through the catalog of a small honey shop. First the server, then the client. By the end you'll know the whole Honig workflow.

The finished crate is [`examples/shop`](https://github.com/AlphaJack/honig/tree/main/examples/shop). Every snippet on these pages comes from it. Clone the repository so you can run the commands as we go:

```sh
git clone https://github.com/AlphaJack/honig
cd honig
```

## Start from the description

Everything starts in `openapi.yaml`. Ours says three things:

- The catalog has products.
- A product is a jar of honey or a beekeeping course.
- Every request needs an API key.

<details>
<summary>The whole <code>openapi.yaml</code></summary>

```yaml
{{#include ../../../examples/shop/openapi.yaml:all}}
```

</details>

`cargo honig generate` turned this file into the module `src/api`. We never edit that module. We write the code around it.

## Implement the `Api` trait

The generated module has a trait, `api::Api`, with one method per operation. Your job is to implement it on a type of your own. That type is where your business logic lives. In a real service it would own a database pool. Our `Catalog` keeps things simple and stores the products in memory:

```rust
{{#include ../../../examples/shop/src/lib.rs:catalog}}
```

Don't worry about `Photo` yet. It shows up in [Files and streams](server-streams.md).

One `use` line keeps the paths of the generated module short. You'll see it in every example of this book:

```rust
{{#include ../../../examples/shop/tests/client.rs:use}}
```

So `api` is the generated module, `ops` has one module per operation and `types` has the schemas. Anything else from the library has a `honig::` path, such as `honig::ReqwestTransport`.

The snippets also write `StatusCode` for `honig::http::StatusCode`. Each file imports it once with `use honig::http::StatusCode;`.

### Your first handler

Let's write the handler of `getProduct`. It returns one product:

```rust
{{#include ../../../examples/shop/src/lib.rs:get-product}}
```

Look at what you didn't write: no routing, no parsing of the path, no status codes. Every handler has this same shape:

- `params` contains the parameters and the body, already decoded into their types. Here `params.product_id` is the `productId` of the path as an `i64`.
- The second argument is the request context, such as who sent the request. This handler ignores it.
- `ops::get_product::Result` is a `Result` with the `Response` enum of the operation or an `api::ApiError`.
- `Response` has one variant per response that the description declares. `getProduct` declares `200` and `404`, so you get `Ok` and `NotFound`. You can't answer anything else by accident.

`self.product` is our own lookup method on `Catalog`. Its `?` answers `500` if the lookup fails.

### Verify the API key

The description declares a security scheme called `apiKey`. So the trait asks you for two more items: the method `verify_api_key` and the type `ApiKey`.

The split of work is simple. Honig finds the key in the request. You say what it grants. Only the staff may add products, and `createProduct` says so with a role of the scheme:

```yaml
{{#include ../../../examples/shop/openapi.yaml:staff}}
```

So the method returns an `api::Granted` with the roles of the key, one `ops::ApiKeyScope` each:

```rust
{{#include ../../../examples/shop/src/lib.rs:verify}}
```

Return `Some` and the request goes through when the key grants every role that the operation requires. When a role is missing the server answers `403` itself. Return `None` and the server answers `401`. Your handlers never see a request that lacks its credentials. `ApiKey` is whatever else your handlers want to know about the sender. The shop needs nothing more, so it's `()`.

> [!TIP]
> Compare secrets with `ct_eq` of the `subtle` crate, as we do here. It compares in constant time. With `==` the duration of the comparison tells an attacker how many leading bytes of a key are right.

[Authentication](authentication.md) covers the other schemes.

### Add a product

`create_product` adds a product. The server has already checked the role, so the handler only stores the product:

```rust
{{#include ../../../examples/shop/src/lib.rs:create-product}}
```

Three things happen here:

- The third argument contains what your `verify_api_key` returned. This handler doesn't need it. [Authentication](authentication.md#what-a-handler-receives) shows a handler that reads it.
- A partner never reaches the handler. The server answers the `403` that the description declares, with the body that `error_response` below fills.
- `params.body` is a `ProductRequest`: a product without its `id`. The `id` is `readOnly` in the description, so the server chooses it. `Product::from_request` moves the request into a product with that `id`. [Types](types.md#request-and-response-types) explains the two types.

### Fill the error body

Some requests never reach a handler. An invalid body is one example: the server refuses it on its own. But our catalog declares its own `Error` schema, and Honig can't guess how to fill it. So the trait asks you for one small function:

```rust
{{#include ../../../examples/shop/src/lib.rs:error_response}}
```

Now every refusal goes out in the error format that your description promises. [Errors](server-errors.md) has the details.

## Serve it

We're nearly done. `api::Server::new` wraps your `Api`, and `into_router()` turns it into an axum `Router`:

```rust
{{#include ../../../examples/shop/src/main.rs:server}}
```

The routes start with `/v1` because that's the path of the `servers` URL in the description.

`telemetry` is a small function of the example. It installs a `tracing` layer that prints one line per request. You'll find it in [Observability](observability.md#write-one-record-per-request).

## Run it

Time to try it. Start the server. `SHOP_API_KEY` sets the API key that it accepts:

```console
$ SHOP_API_KEY=secret cargo run -p shop -- serve
serving the catalog on http://127.0.0.1:3000/v1
```

Now send a product with that key. We break the rules on purpose: this SKU doesn't match the `pattern` of the description.

```console
$ curl -X POST http://127.0.0.1:3000/v1/products \
    -H 'X-API-Key: secret' -H 'Content-Type: application/json' \
    -d '{"kind": "jar", "name": "Acacia honey", "sku": "acacia"}' \
    -w '\n%{http_code}\n'
{"message":"/body/sku: does not match `^[A-Z]{3}-[0-9]{4}$`"}
400
```

The server answered `400` before any handler ran, and the body is the `Error` schema of the catalog. You didn't write a single line of validation.

The server also printed one line for this request. Here it is on several lines:

```json
{
  "duration_us": 786,
  "error.type": "invalid",
  "http.request.body.size": 56,
  "http.request.method": "POST",
  "http.response.body.size": 61,
  "http.response.status_code": 400,
  "http.route": "/products",
  "operation": "create_product",
  "otel.kind": "server",
  "otel.name": "POST /products",
  "schemes": "apiKey",
  "scopes": "staff",
  "violations": 1
}
```

That's a wide event: one record with the facts of the request, built from the `tracing` span that Honig opens for it. [Observability](observability.md) shows how the shop prints it.

Next: [use the client](tutorial-client.md) that Honig generated for the same description.
