# Change the API

{{#include ../../../README.md:update}}

This page makes two changes to the catalog and shows the compile error of each.

## Add an operation

Add an operation that restocks a product to `openapi.yaml`:

```yaml
  /products/{productId}/restock:
    post:
      operationId: restockProduct
      parameters:
        - name: productId
          in: path
          required: true
          schema:
            type: integer
            format: int64
      responses:
        '204':
          description: Restocked
```

Generate and build:

```console
$ cargo honig generate
$ cargo check
error[E0046]: not all trait items implemented, missing: `restock_product`
  --> examples/shop/src/lib.rs:70:1
   |
70 |   impl api::Api for Catalog {
   |   ^^^^^^^^^^^^^^^^^^^^^^^^^ missing `restock_product` in implementation
```

The server does not build until `Catalog` has a `restock_product` method. Write it like the other handlers of [Write the server](tutorial-server.md#implement-the-api-trait): it receives `params` and `ctx` and returns the `Response` of its operation.

## Add a response

Add a `410` response to `getProduct`:

```yaml
        '410':
          description: Discontinued
```

Generate and build again:

```console
$ cargo honig generate
$ cargo check --all-targets
error[E0004]: non-exhaustive patterns: `shop::api::operations::get_product::Response::Gone` not covered
   --> examples/shop/src/main.rs:162:15
    |
162 |         match self.client.get_product(ops::get_product::Params::new(id)).await? {
    |               ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ pattern `shop::api::operations::get_product::Response::Gone` not covered
```

The error is in the `get` method of [Use the client](tutorial-client.md#call-an-operation). Each `match` on the response of `get_product` needs a `Gone` arm. Write it like the `NotFound` arm next to it.

The variant `Gone` comes from the status. `410` has the reason phrase "Gone" in HTTP, as `404` has "Not Found". A variant is always the reason phrase of its status in Rust spelling.

## Keep the module fresh in CI

`cargo honig generate --check` writes nothing and exits with 1 when the module is stale. After an edit to the description without `generate` it prints:

```console
$ cargo honig generate --check
stale generated code in src/api:
  types.rs (changed)
  operations.rs (changed)
  client.rs (changed)
  server.rs (changed)
run `cargo honig generate`
```

You now know the whole loop: edit the description, generate, fix the compile errors. The [guides](types.md) explain each part in depth.
