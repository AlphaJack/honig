# Use the client

The server is running. Now let's call it. Honig generated a `Client` from the same description, with one method per operation.

The `shop` binary of the example uses that client in its commands. We'll look at two things: how the binary creates the client and how its `get` command calls `getProduct`.

## Create a client

```rust
{{#include ../../../examples/shop/src/cli.rs:client}}
```

A client needs two things: a way to send requests and a credential.

- The transport sends the requests. This one needs the `reqwest` feature of `honig`. [Adapters](adapters.md) lists the others.
- The URL ends in `/api/internal/v1`, the path of the `servers` URL in the description.
- `with_bearer` sets the credential. The method exists because the description declares the scheme `bearer`.
- `Client` is an alias of the example. It only shortens the signatures.

## Call an operation

```rust
{{#include ../../../examples/shop/src/cli.rs:get}}
```

`Params::new` accepts the required parameters. `getProduct` declares `200` and `404`, so the `match` has the arms `Ok` and `NotFound`. Its `If-None-Match` header adds `NotModified`. The compiler makes sure you handle all three. A command that needs only the success calls `into_result` instead of a `match`: the `add` command gets the product, and any other response becomes an `Err`.

One thing trips people up at first: `Ok` appears with two meanings. A call returns a Rust `Result` around the `Response`. A declared `404` is a response that the description promises, so it's not an `Err`:

| What arrives | The call returns |
|---|---|
| The `200` | `Ok(Response::Ok { body, etag })` |
| The declared `404` | `Ok(Response::NotFound(error))` |
| An undeclared status, or no answer | `Err(api::ClientError)` |

## Run it

Start the server as in [Write the server](tutorial-server.md#run-it). Then run these commands in another terminal:

```console
$ SHOP_TOKEN=secret cargo run -p shop -- add "Acacia honey" --kind jar --sku ACA-0001
{
  "id": 0,
  "kind": "jar",
  "name": "Acacia honey",
  "sku": "ACA-0001"
}
$ SHOP_TOKEN=secret cargo run -p shop -- get 0
{
  "id": 0,
  "kind": "jar",
  "name": "Acacia honey",
  "sku": "ACA-0001"
}
$ SHOP_TOKEN=secret cargo run -p shop -- get 7
Error: no such product
$ SHOP_TOKEN=invalid cargo run -p shop -- add "Acacia honey" --kind jar
Error: status 401 (Default): {"message":"Unauthorized"}
$ SHOP_TOKEN=secret cargo run -p shop -- add "Acacia honey" --kind jar --sku acacia
error: invalid value 'acacia' for '--sku <SKU>': does not match `^[A-Z]{3}-[0-9]{4}$`
```

Let's go through what happened:

| Command | What happened |
|---|---|
| `add` | The server chose the `id` and returned it with the product. |
| `get 0` | The server answered the `200` for that `id`. |
| `get 7` | No product has this `id`. The server answered the declared `404`. |
| `add` with an invalid token | The server answered `401` before any handler ran. `createProduct` declares a `default` response, so the client got the `Default` variant and `into_result` returned it as an error. |
| `add` with an invalid `--sku` | Nothing was sent! The SKU is a [checked type](types-checked.md), so the command line refused it. |

Look at the last row again. The same `pattern` protects the server and the client, and you wrote it once, in the description.

Next: [change the API](tutorial-change.md) and let the compiler find the code to update.
