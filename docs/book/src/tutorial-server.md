# Write the server

In this tutorial we walk through the internal API of a small honey shop: the catalog of its products. First the server, then the client. By the end you'll know the whole Honig workflow.

The finished crate is [`examples/shop`](https://github.com/AlphaJack/honig/tree/main/examples/shop). Every snippet on these pages comes from it. Clone the repository so you can run the commands as we go:

```sh
git clone https://github.com/AlphaJack/honig
cd honig
```

## Start from the description

Everything starts in `internal.yaml`. Ours says three things:

- The catalog has products.
- A product is a jar of honey or a beekeeping course.
- Every request needs a bearer token.

<details>
<summary>The whole <code>internal.yaml</code></summary>

```yaml
{{#include ../../../examples/shop/internal.yaml:all}}
```

</details>

`cargo honig generate` turned this file into the module `src/api/internal`. The shop also has a public API, `public.yaml` in `src/api/public`. This tutorial needs only the internal one. We never edit that module. We write the code around it.

## Implement the `Api` trait

The generated module has a trait, `Api`, with one method per operation. Your job is to implement it on a type of your own. That type is where your business logic lives. In a real service it would own a database pool. Our `Shop` keeps things simple and stores the products in a `Catalog` in memory:

```rust
{{#include ../../../examples/shop/src/internal.rs:catalog}}
```

Don't worry about `Photo` yet. It shows up in [Files and streams](server-streams.md).

One `use` line keeps the paths of the generated module short. You'll see it in every example of this book:

```rust
{{#include ../../../examples/shop/tests/client.rs:use}}
```

So `api` is the generated module of the internal API, `ops` has one module per operation and `types` has the schemas. Anything else from the library has a `honig::` path, such as `honig::ReqwestTransport`.

The snippets also write `StatusCode` for `honig::http::StatusCode`. Each file imports it once with `use honig::http::StatusCode;`.

### Your first handler

Let's write the handler of `getProduct`. It returns one product:

```rust
{{#include ../../../examples/shop/src/internal.rs:get-product}}
```

Look at what you didn't write: no routing, no parsing of the path, no status codes. Every handler has this same shape:

- `req.params` contains the parameters and the body, already decoded into their types. Here `req.params.product_id` is the `productId` of the path as an `i64`.
- `req.security` is what your `verify_bearer` returned, and `req.ctx` is the rest of the request. This handler ignores both.
- The handler returns the `Response` enum of the operation, or an `api::ApiError`.
- `Response` has one variant per response that the description declares. `getProduct` declares `200` and `404`, so you get `Ok` and `NotFound`. You can't answer anything else by accident.

`self.catalog.product` is our own lookup method on `Catalog`.

### Verify the bearer token

The description declares a security scheme called `bearer`. So the trait asks you for two more items: the method `verify_bearer` and the type `Bearer`.

The split of work is simple. Honig finds the token in the request. You say what it grants. Only the staff may add products, and `createProduct` says so with a role of the scheme:

```yaml
{{#include ../../../examples/shop/internal.yaml:staff}}
```

So the method returns an `api::Granted` with the roles of the token, one `ops::BearerScope` each:

```rust
{{#include ../../../examples/shop/src/internal.rs:verify}}
```

Return `Some` and the request goes through when the token grants every role that the operation requires. When a role is missing the server answers `403` itself. Return `None` and the server answers `401`. Your handlers never see a request that lacks its credentials. `Bearer` is whatever else your handlers want to know about the sender. The shop needs nothing more, so it's `()`.

> [!TIP]
> Compare secrets with `ct_eq` of the `subtle` crate, as we do here. It compares in constant time. With `==` the duration of the comparison tells an attacker how many leading bytes of a token are right.

[Authentication](authentication.md) covers the other schemes.

### Add a product

`create_product` adds a product. The server has already checked the role, so the handler only stores the product:

```rust
{{#include ../../../examples/shop/src/internal.rs:create-product}}
```

Three things happen here:

- The second argument contains what your `verify_bearer` returned. This handler doesn't need it. [Authentication](authentication.md#read-the-credential-in-a-handler) shows a handler that reads it.
- A service without the role never reaches the handler. The server answers the `403` that the description declares, with the body that `error_response` below fills.
- `req.params.body` is a `ProductRequest`: a product without its `id`. The `id` is `readOnly` in the description, so the server chooses it. `Product::from_request` moves the request into a product with that `id`. [Types](types.md#tell-request-and-response-types-apart) explains the two types.

### Fill the error body

Some requests never reach a handler. An invalid body is one example: the server refuses it on its own. But our catalog declares its own `Error` schema, and Honig can't guess how to fill it. So the trait asks you for one small function:

```rust
{{#include ../../../examples/shop/src/internal.rs:error_response}}
```

Now every refusal goes out in the error format that your description promises. [Errors](server-errors.md) has the details.

## Serve it

We're nearly done. `api::Server::new` wraps your `Api`, and `into_service()` turns it into a service that axum serves. The shop serves both APIs from one `Shop`:

```rust
{{#include ../../../examples/shop/src/cli.rs:server}}
```

Each API serves under the path of the `servers` URL of its description: `/api/v1` and `/api/internal/v1`. `nest_service` gives each API its prefix, so the two routers never share a path.

`with_graceful_shutdown` stops the server once `shutdown` resolves. It accepts no new connection and lets the open requests finish. The shop's `main` passes Ctrl+C, and a test passes a channel of its own.

`telemetry` is a small function of the example. It installs a `tracing` layer that prints one line per request. You'll find it in [Observability](observability.md#write-one-record-per-request).

## Run it

Time to try it. Start the server. `SHOP_TOKEN` sets the bearer token that it accepts:

```console
$ SHOP_TOKEN=secret cargo run -p shop -- serve
serving the honey shop on http://127.0.0.1:3000
```

Now send a product with that token. We break the rules on purpose: this SKU doesn't match the `pattern` of the description.

```console
$ curl -X POST http://127.0.0.1:3000/api/internal/v1/products \
    -H 'Authorization: Bearer secret' -H 'Content-Type: application/json' \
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
  "schemes": "bearer",
  "scopes": "staff",
  "violations": 1
}
```

That's a wide event: one record with the facts of the request, built from the `tracing` span that Honig opens for it. [Observability](observability.md) shows how the shop prints it.

Next: [use the client](tutorial-client.md) that Honig generated for the same description.
