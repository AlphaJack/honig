# Change the API

APIs change. This is where Honig pays off: you change the description, and the compiler shows you the rest.

```mermaid
flowchart LR
    edit["Edit internal.yaml"] --> generate["cargo honig generate"]
    generate --> check["cargo check"]
    check -- "compile errors" --> fix["Fix your code"]
    fix --> check
    check -- "it builds" --> done["Done"]
```

{{#include ../../../README.md:update}}

Let's make two changes to the catalog and watch the compiler react to each.

## Add an operation

Add an operation that restocks a product to `internal.yaml`:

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
hint: add the handler of the new operation `restock_product` to your `impl api::Api`:
    async fn restock_product(
        &self,
        params: ops::restock_product::Params,
        security: ops::restock_product::Security<Self>,
        ctx: &api::Context<'_>,
    ) -> ops::restock_product::Result {
        todo!()
    }

$ cargo check
error[E0046]: not all trait items implemented, missing: `restock_product`
  --> examples/shop/src/internal.rs:86:1
   |
86 |   impl api::Api for Shop {
   |   ^^^^^^^^^^^^^^^^^^^^^^ missing `restock_product` in implementation
```

The server doesn't build until `Shop` has a `restock_product` method. And you don't have to work out the signature: `generate` printed the whole method with a `todo!()` body. Paste it into the `impl` and fill it in like the handlers of [Write the server](tutorial-server.md#implement-the-api-trait).

## Add a response

Now add a `410` response to `getProduct`:

```yaml
        '410':
          description: Discontinued
```

Generate and build again:

```console
$ cargo honig generate
$ cargo check --all-targets
error[E0004]: non-exhaustive patterns: `shop::api::internal::operations::get_product::Response::Gone` not covered
   --> examples/shop/src/main.rs:165:11
    |
165 |     match client.get_product(ops::get_product::Params::new(id)).await? {
    |           ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ pattern `shop::api::internal::operations::get_product::Response::Gone` not covered
```

This time the error is on the client side, in the `get` function of [Use the client](tutorial-client.md#call-an-operation). Every `match` on the response of `get_product` needs a `Gone` arm. Write it like the `NotFound` arm next to it.

Where does the name `Gone` come from? From the status. `410` has the reason phrase "Gone" in HTTP, just as `404` has "Not Found". A variant is always the reason phrase of its status in Rust spelling. [Names](names.md) lists the other rules.

## You know the loop now

Edit the description, generate, fix the compile errors. That's all there is to it.

From here, the [guides](types.md) explain each part in depth. Pick the one you need.
