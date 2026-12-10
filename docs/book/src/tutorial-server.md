# Write the server

In this tutorial we walk through a small honey shop's internal API covering its product catalog. First the server, then the client. By the end you'll know the whole Honig workflow.

The finished crate is `examples/shop`. Clone the repository so you can run the commands as we go:

```sh
git clone https://github.com/AlphaJack/honig
cd honig
```

## Start from the description

Everything starts in `examples/shop/internal.yaml`. Ours says three things:

- The catalog has products.
- A product is a jar of honey or a beekeeping course.
- Every request needs a bearer token.

<details>
<summary>The whole <code>internal.yaml</code></summary>

```yaml
{{#include ../../../examples/shop/internal.yaml:all}}
```

</details>

`cargo honig generate` turns this file into the module `examples/shop/src/api/internal`, as configured in `examples/shop/Cargo.toml`:

```toml
{{#include ../../../examples/shop/Cargo.toml:internal}}
```

The shop also has a public API meant for web clients, but this tutorial needs only the internal one.
We never edit these generated module, we only write the code around them.

## Implement the `Api` trait

Each generated module has a trait, `Api`, with one method per operation. Your job is to implement it on your own type. That type is where your business logic lives. In a real service it would own a database pool. Our `Shop` keeps things simple and stores the products in a `Catalog` in memory:

```rust
{{#include ../../../examples/shop/src/internal.rs:catalog}}
```

Don't worry about `Photo` and the feed yet. This tutorial doesn't need them.

`Shop` stores the catalog in its `catalog` field, next to the tokens that `verify_bearer` checks below. Each handler reaches the products through `self.catalog`.

One `use` line keeps the generated module's paths short. You'll see it in every example of this book:

```rust
{{#include ../../../examples/shop/tests/client.rs:use}}
```

So `api` is the internal API's generated module, `ops` has one module per operation and `types` has the schemas. Anything else from the library has a `honig::` path, like `honig::ReqwestTransport`.

### Your first handler

Let's write the handler of the `getProduct` operationbut. It returns one product:

```rust
{{#include ../../../examples/shop/src/internal.rs:get-product}}
```

Look at what you didn't write: no routing, no path parsing, no status codes. Every handler has this same shape:

- `req.params` contains the parameters and the body, already decoded into their types. Here `req.params.product_id` is the path's `productId` as an `i64`.
- Everything else that a handler receives, such as the sender and the headers, is in [Write a handler](server.md#write-a-handler). This one needs none of it.
- The handler returns the operation's `Response` enum, or an `api::ApiError`.
- `Response` has one variant per response that the description declares. `getProduct` declares `200` and `404`, so you get `Ok` and `NotFound`. You can't answer anything else by accident.

`self.catalog.product` is our own lookup method on the in-memory `Catalog`.

### Verify the bearer token

The description declares a security scheme called `bearer`. So the trait asks you for two more items: the method `verify_bearer` and the type `Bearer`.

The split of work is simple. Honig finds the token in the request. You say what it grants. Only the staff may add products, and `createProduct` says so with a scheme role:

```yaml
{{#include ../../../examples/shop/internal.yaml:staff}}
```

So the method returns an `api::Granted` with the token's roles, one `ops::BearerScope` each. `self.token` is the staff token: `SHOP_TOKEN` when you start the shop, as we will below, and `TOKEN` when an example builds the shop in memory. `self.service_token` is the token of another shop service. Without one no service passes:

```rust
{{#include ../../../examples/shop/src/internal.rs:verify}}
```

Return `Some` and the request goes through when the token grants every role that the operation requires. When a role is missing the server answers `403` itself. Return `None` and the server answers `401`. Your handlers never see a request that lacks its credentials. [Check who sent a request](authentication.md) shows the other kinds of scheme. `Bearer` is whatever else your handlers want to know about the sender. The shop needs nothing more, so it's `()`. The shop's other two schemes, `staff` and `warehouse`, ask for two more types like `Bearer`. 

### Add a product

`create_product` adds a product. The server has already checked the role, so the handler only stores the product:

```rust
{{#include ../../../examples/shop/src/internal.rs:create-product}}
```

Two things happen here:

- A service without the role never reaches the handler. The server answers the `403` that the description declares, with the body that `error_response` below fills.
- `req.params.body` is a `ProductRequest`: a product without its `id`. The `id` is `readOnly` in the description, so the server chooses it. `Product::from_request` moves the request into a product with that `id`.

### Fill the error body

Some requests never reach a handler. An invalid body is one example: the server rejects it on its own. But our catalog declares its own `Error` schema, and Honig by default sends one standard body that doesn't match it. For a product whose `sku` breaks the description's `pattern`, the default body is RFC 9457 problem details:

```json
{{#include generated/tutorial/default-error-body.json}}
```

So the trait asks you for one small function:

```rust
{{#include ../../../examples/shop/src/internal.rs:error_response}}
```

Now every rejection goes out in the error format that your description promises. The same product now gets this body:

```json
{{#include generated/tutorial/error-body.json}}
```

## Serve it

We're nearly done. `api::Server::new` wraps your `Api`, and `into_service()` turns it into a service that axum serves. The shop serves both APIs from one `Shop`:

```rust
{{#include ../../../examples/shop/src/cli.rs:server}}
```

Each API serves under the path of its description's `servers` URL: `/api/v1` and `/api/internal/v1`. `nest_service` gives each API its prefix, so the two routers never share a path.

`with_graceful_shutdown` stops the server once `shutdown` resolves. It accepts no new connection and lets the open requests finish.

## Run it

Time to try it. Start the server. `SHOP_TOKEN` sets the bearer token that it accepts:

```console
{{#include generated/tutorial/serve.console}}
```

Now send a product with that token. We break the rules on purpose: this SKU doesn't match the description's `pattern`.

```console
{{#include generated/tutorial/request.console}}
```

The server answered `400` before any handler ran, and the body is the catalog's `Error` schema. You didn't write a single line of validation.

The server also printed one line for this request. Here it is on several lines:

```json
{{#include generated/tutorial/wide-event.json}}
```

That's a wide event: one record with the request's facts, built from the `tracing` span that Honig opens for it. A `tracing` layer in the shop prints it.

Next: [use the client](tutorial-client.md) that Honig generated for the same description.
