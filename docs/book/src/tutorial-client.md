# Use the client

The generated `Client` has one method per operation. The `shop` binary of the example has one command per call. This page shows the code behind two of them: `add-physical` and `get`.

## Create a client

The binary builds one client and passes it to each command:

```rust
{{#include ../../../examples/shop/src/main.rs:client}}
```

- A transport sends the requests. `ReqwestTransport` sends them with `reqwest`. [Adapters](adapters.md) lists the other transports.
- `with_api_key` sets the credential. The client has one such setter per security scheme of the description. `key` is the value of `SHOP_API_KEY`.

## Call an operation

`add-physical` builds a product from its arguments and passes it to this function:

```rust
{{#include ../../../examples/shop/src/main.rs:add}}
```

- `Params::new` accepts the required parameters. `create_product` needs a body.
- `match` handles each declared response. `createProduct` declares `201`, `403` and a `default`. So its `Response` has the variants `Created`, `Forbidden` and `Default`.

`get` runs this function:

```rust
{{#include ../../../examples/shop/src/main.rs:get}}
```

`getProduct` declares `200` and `404`, so its `Response` has the variants `Ok` and `NotFound`.

## What a call returns

A call returns a Rust `Result` around the `Response`. So `Ok` appears with two meanings:

| What arrives | The call returns |
|---|---|
| The `200` | `Ok(Response::Ok(product))` |
| The declared `404` | `Ok(Response::NotFound(error))` |
| An undeclared status, or no answer | `Err(api::ClientError)` |

The outer `Ok` is the `Result`: a declared response arrived. The inner `Response::Ok` is the `200` of the description.

## Run it

Start the server as in [Write the server](tutorial-server.md). Then run the two commands in another terminal. They send the API key in `SHOP_API_KEY`:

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

`add-physical` printed the `Created` variant. `get 7` printed the message of the `NotFound` variant.

The key `partner` belongs to a partner. The server answers the declared `403`, and `add` prints the message of the `Forbidden` variant:

```console
$ SHOP_API_KEY=partner cargo run -p shop -- add-physical "Desk lamp"
Error: "only staff add products"
```

The SKU is a [checked type](types-checked.md). The `--sku` argument is a `types::PhysicalSku`, so an invalid SKU stops the command before it sends anything:

```console
$ SHOP_API_KEY=secret cargo run -p shop -- add-physical "Desk lamp" --sku lamp
error: invalid value 'lamp' for '--sku <SKU>': does not match `^[A-Z]{3}-[0-9]{4}$`
```

Next: [change the API](tutorial-change.md) and let the compiler find the code to update.
