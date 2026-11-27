# Use the client

The generated `Client` has one method per operation. This function creates a product and fetches it back:

```rust
{{#include ../../../examples/shop/tests/client.rs:client}}
```

Four things happen here:

1. A transport sends the requests. `ReqwestTransport` sends them with `reqwest`. [Adapters](adapters.md) lists the other transports.
2. `with_api_key` sets the credential. The client has one such setter per security scheme of the description.
3. `Params::new` accepts the required parameters. `create_product` needs a body and `get_product` needs a product ID.
4. `match` handles each declared response. `get_product` declares `200` and `404`, so its `Response` has the variants `Ok` and `NotFound`.

A call returns a Rust `Result` around the `Response`. So `Ok` appears with two meanings:

| What arrives | The call returns |
|---|---|
| The `200` | `Ok(Response::Ok(product))` |
| The declared `404` | `Ok(Response::NotFound(error))` |
| An undeclared status, or no answer | `Err(api::ClientError)` |

The outer `Ok` is the `Result`: a declared response arrived. The inner `Response::Ok` is the `200` of the description.

## Run it

Start the server as in [Write the server](tutorial-server.md). Then run the client commands of the shop in another terminal. They send the API key in `SHOP_API_KEY`:

```console
$ SHOP_API_KEY=secret cargo run -p shop -- add-physical "Desk lamp" --sku LMP-0001 --fragile
{
  "kind": "physical",
  "name": "Desk lamp",
  "fragile": true,
  "sku": "LMP-0001"
}
$ SHOP_API_KEY=secret cargo run -p shop -- get 7
Error: "no such product"
```

The SKU is a [checked type](types-checked.md). The client validates it before it sends anything:

```console
$ SHOP_API_KEY=secret cargo run -p shop -- add-physical "Desk lamp" --sku lamp
Error: BuildError(Violation { instance_location: "", message: "does not match `^[A-Z]{3}-[0-9]{4}$`" })
```

Next: [change the API](tutorial-change.md) and let the compiler find the code to update.
