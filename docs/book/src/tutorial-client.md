# Use the client

The generated `Client` has one method per operation. The `shop` binary of the example calls it from its commands. This page shows how the binary creates the client and how its `get` command calls `getProduct`.

## Create a client

```rust
{{#include ../../../examples/shop/src/main.rs:client}}
```

- The transport sends the requests. It needs the `reqwest` feature of `honig`. [Adapters](adapters.md) lists the other transports.
- The URL ends in `/v1`, the path of the `servers` URL in the description.
- `with_api_key` sets the credential. `key` is the value of `SHOP_API_KEY`.
- `Client` and `Failure` are two aliases of the example. They only shorten the signatures.

## Call an operation

```rust
{{#include ../../../examples/shop/src/main.rs:get}}
```

`Params::new` accepts the required parameters. `getProduct` declares `200` and `404`, so the `match` has the arms `Ok` and `NotFound`. The `add` command calls `create_product` in the same way.

A call returns a Rust `Result` around the `Response`. So `Ok` appears with two meanings:

| What arrives | The call returns |
|---|---|
| The `200` | `Ok(Response::Ok(product))` |
| The declared `404` | `Ok(Response::NotFound(error))` |
| An undeclared status, or no answer | `Err(api::ClientError)` |

## Run it

Start the server as in [Write the server](tutorial-server.md). Then run the commands in another terminal:

```console
$ SHOP_API_KEY=secret cargo run -p shop -- add "Desk lamp" --kind physical --sku LMP-0001
{
  "id": 0,
  "kind": "physical",
  "name": "Desk lamp",
  "sku": "LMP-0001"
}
$ SHOP_API_KEY=secret cargo run -p shop -- get 0
{
  "id": 0,
  "kind": "physical",
  "name": "Desk lamp",
  "sku": "LMP-0001"
}
$ SHOP_API_KEY=secret cargo run -p shop -- get 7
Error: "no such product"
$ SHOP_API_KEY=invalidkey cargo run -p shop -- add "Desk lamp" --kind physical
Error: "401: Unauthorized"
$ SHOP_API_KEY=secret cargo run -p shop -- add "Desk lamp" --kind physical --sku lamp
error: invalid value 'lamp' for '--sku <SKU>': does not match `^[A-Z]{3}-[0-9]{4}$`
```

| Command | What happened |
|---|---|
| `add` | The server chose the `id` and returned it with the product. |
| `get 0` | The server answered the `200` for that `id`. |
| `get 7` | No product has this `id`. The server answered the declared `404`. |
| `add` with an invalid key | The server answered `401` before any handler ran. `createProduct` declares a `default` response, so the client got the `Default` variant. |
| `add` with an invalid `--sku` | Nothing was sent. The SKU is a [checked type](types-checked.md), so the command line refused it. |

Next: [change the API](tutorial-change.md) and let the compiler find the code to update.
