# Write the server

This tutorial builds the catalog of a small shop. The code is the crate [`examples/shop`](https://github.com/AlphaJack/honig/tree/main/examples/shop) of the repository.

## The description

The catalog has products. A product is physical or digital. Each request needs an API key.

<details>
<summary>The whole <code>openapi.yaml</code></summary>

```yaml
{{#include ../../../examples/shop/openapi.yaml:all}}
```

</details>

`cargo honig generate` writes `src/api` from this file.

## Implement the `Api` trait

The generated `api::Api` trait has one method per operation. Your type implements it. Here `Catalog` stores the products in memory. The excerpt shows the first three operations:

```rust
{{#include ../../../examples/shop/src/lib.rs:catalog}}
```

The code of this book shortens the paths of the generated module with one `use` line:

```rust
{{#include ../../../examples/shop/tests/client.rs:use}}
```

Each handler has the same shape:

- `params` contains the parameters and the body. They are already decoded into their types. The body of `create_product` is a `ProductRequest`, a product without its `id`. The server chooses the `id`.
- `ctx` contains the request context, such as who sent the request. `create_product` uses it to refuse a partner.
- The return value is a variant of the `Response` enum of the operation. The enum has one variant per response that the description declares.

`verify_api_key` maps the API key to a `Role`: the staff or a partner. The trait has it because the description declares the `apiKey` scheme. [Authentication](authentication.md) explains it.

`error_response` writes the error body for a request that the server refuses. The trait asks for it because the catalog declares its own `Error` schema. [Errors](server-errors.md) explains it.

## Serve it

`api::Server::new` wraps your `Api`. `into_router()` turns the server into an axum `Router`:

```rust
{{#include ../../../examples/shop/src/main.rs:server}}
```

## Run it

Start the server from a clone of the repository. `SHOP_API_KEY` sets the API key that the server accepts:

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
