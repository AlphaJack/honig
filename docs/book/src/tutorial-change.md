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
        - {name: productId, in: path, required: true, schema: {type: integer, format: int64}}
      responses:
        '204': {description: Restocked}
```

Generate and build:

```console
$ cargo honig generate
$ cargo check
error[E0046]: not all trait items implemented, missing: `restock_product`
  --> examples/shop/src/lib.rs:51:1
   |
51 |   impl api::Api for Catalog {
   |   ^^^^^^^^^^^^^^^^^^^^^^^^^ missing `restock_product` in implementation
```

The server does not build until `Catalog` has a `restock_product` method.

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
  --> examples/shop/tests/client.rs:11:11
   |
11 |     match client.get_product(ops::get_product::Params::new(0)).await? {
   |           ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ pattern `shop::api::operations::get_product::Response::Gone` not covered
```

Each `match` on the response of `get_product` needs a `Gone` arm.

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
