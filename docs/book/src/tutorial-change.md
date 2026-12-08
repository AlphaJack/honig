# Change the API

APIs change. In this chapter we change the shop's description twice and let the compiler show us every line to update. This is where Honig pays off.

```mermaid
flowchart LR
    edit["Edit internal.yaml"] --> generate["cargo honig generate"]
    generate --> check["cargo check"]
    check -- "compile errors" --> fix["Fix your code"]
    fix --> check
    check -- "it builds" --> done["Done"]
```

{{#include ../../../README.md:update}}

We run every command of this chapter in the shop's crate:

```console
$ cd examples/shop
```

## Add an operation

Add an operation that restocks a product to `internal.yaml`:

```yaml
{{#include ../manifests/tutorial/restock.yaml}}
```

Generate and build:

```console
{{#include generated/tutorial/restock.console}}
```

The server doesn't build until `Shop` has a `restock_product` method. And you don't have to work out the signature: `generate` printed the whole method with a `todo!()` body, and the `use` line that its paths need, which `internal.rs` already has. Paste the method into the `impl` and fill it in like the handlers we wrote for the server. Its argument is `_req` until the body uses it: then rename it `req`.

The error in `layers.rs` points at the shop's rate limit. It gives each operation a cost, and its `match` lists every operation, so a new one waits for our decision. Restocking writes: add `RestockProduct` to the arm that costs `WRITE`.

## Add a response

Now add a `410` response to `getProduct`:

```yaml
{{#include ../manifests/tutorial/discontinued.yaml}}
```

Generate and build again:

```console
{{#include generated/tutorial/discontinued.console}}
```

This time the error is on the client side, in the `get` function that we read in the last chapter. A `410` is no success, so it is a variant of `get_product`'s `Error`, and the `match` needs an arm for it. Write it like the `NotFound` arm next to it.

Where does the name `Gone` come from? From the status. `410` has the reason phrase "Gone" in HTTP, just as `404` has "Not Found". A variant is always its status's reason phrase, spelled as Rust.

## You know the loop now

Edit the description, generate, fix the compile errors. That's all there is to it.

Next: the [examples](types.md) run each part as a program. Pick the one you need.
