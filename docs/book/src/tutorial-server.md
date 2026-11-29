# Write the server

This tutorial reads through a finished crate: the catalog of a small shop. The crate is [`examples/shop`](https://github.com/AlphaJack/honig/tree/main/examples/shop) of the repository. Clone the repository to run the commands of this tutorial:

```sh
git clone https://github.com/AlphaJack/honig
cd honig
```

## Read the description

The catalog has products. A product is physical or digital. Each request needs an API key.

<details>
<summary>The whole <code>openapi.yaml</code></summary>

```yaml
{{#include ../../../examples/shop/openapi.yaml:all}}
```

</details>

`cargo honig generate` writes `src/api` from this file.

## Implement the `Api` trait

The generated `api::Api` trait has one method per operation. Your type implements it. In the shop that type is `Catalog`. It stores the products in memory, in a `Vec` behind a `Mutex`.

The code of this book shortens the paths of the generated module with one `use` line:

```rust
{{#include ../../../examples/shop/tests/client.rs:use}}
```

`api` is the generated module. It re-exports the items of the `honig` crate that its signatures use, such as `api::ApiError`. Every other item of the library has a `honig::` path, such as `honig::ReqwestTransport` and `honig::CacheValidators`.

The snippets also write `StatusCode` for `honig::http::StatusCode`. Each file imports it once with `use honig::http::StatusCode;`.

### Write a handler

The method of `getProduct` returns one product:

```rust
{{#include ../../../examples/shop/src/lib.rs:get-product}}
```

Every handler has this shape:

- `params` contains the parameters and the body. They are already decoded into their types. `params.product_id` is the `productId` of the path as an `i64`.
- The second argument is the request context, such as who sent the request. This handler ignores it.
- `ops::get_product::Result` is a `Result` with the `Response` enum of the operation or an `api::ApiError`.
- `Response` has one variant per response that the description declares. `getProduct` declares `200` and `404`, so the variants are `Ok` and `NotFound`.

`self.product` is a method of `Catalog` that looks the product up. Its `?` answers `500` when the lookup fails.

### Verify the API key

The trait asks for two more items because the description declares the security scheme `apiKey`: the type `ApiKey` and the method `verify_api_key`. The method says who a key belongs to. The type is whatever your code wants to know about that sender. The shop uses a `Role`:

```rust
{{#include ../../../examples/shop/src/lib.rs:role}}
```

```rust
{{#include ../../../examples/shop/src/lib.rs:verify}}
```

`Some(role)` lets the request through. `None` answers `401`. [Authentication](authentication.md) explains the other schemes.

The example compares the key with `==`. A real server looks up a hash of the key or compares in constant time, because the time of `==` tells an attacker how many leading bytes are right.

### Use the sender in a handler

`create_product` adds a product. Only the staff may do that:

```rust
{{#include ../../../examples/shop/src/lib.rs:create-product}}
```

- `ctx.security` contains what `verify_api_key` returned. `Security` is an enum with one variant per alternative that the operation accepts. This operation accepts only the API key, so the `let` needs no `match`.
- A partner gets the `403` that the description declares, as the variant `Forbidden`.
- `params.body` is a `ProductRequest`: a product without its `id`. The `id` is `readOnly` in the description, so the server chooses it. [Types](types.md#request-and-response-types) explains the two types.

### Fill the error body

The server refuses some requests before a handler runs, such as one with an invalid body. The catalog declares its own `Error` schema, so the trait asks for the function that fills it:

```rust
{{#include ../../../examples/shop/src/lib.rs:error_response}}
```

[Errors](server-errors.md) explains when the trait asks for it.

## Serve it

`api::Server::new` wraps your `Api`. `into_router()` turns the server into an axum `Router`:

```rust
{{#include ../../../examples/shop/src/main.rs:server}}
```

The routes start with `/v1`. That is the path of the `servers` URL in the description.

`logged` is a function of the example. It adds a layer that prints one line per request. [Observability](observability.md#send-the-event-to-your-logs) shows it.

## Run it

Start the server. `SHOP_API_KEY` sets the API key that the server accepts:

```console
$ SHOP_API_KEY=secret cargo run -p shop -- serve
serving the catalog on http://127.0.0.1:3000/v1
```

Send a product with that key. Its SKU breaks the `pattern` of the description:

```console
$ curl -X POST http://127.0.0.1:3000/v1/products \
    -H 'X-API-Key: secret' -H 'Content-Type: application/json' \
    -d '{"kind": "physical", "name": "Desk lamp", "sku": "lamp"}' \
    -w '\n%{http_code}\n'
{"message":"/body/sku: does not match `^[A-Z]{3}-[0-9]{4}$`"}
400
```

The server answered `400` before any handler ran. The body is the `Error` schema of the catalog.

The server also prints one line per request. It is shown on several lines here:

```json
{
  "duration_us": 964,
  "error": "invalid",
  "method": "POST",
  "operation": "create_product",
  "request_bytes": 56,
  "response_bytes": 61,
  "route": "/products",
  "schemes": [
    "apiKey"
  ],
  "status": 400,
  "violations": 1
}
```

[Observability](observability.md) explains this event.

Next: [use the client](tutorial-client.md) that Honig generated.
