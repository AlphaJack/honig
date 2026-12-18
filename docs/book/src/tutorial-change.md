# Change the API

In this chapter we change the shop's description twice and let the compiler show us every line to update.

```mermaid
flowchart LR
    description@{ shape: doc, label: "internal.yaml" }
    generate@{ shape: hex, label: "cargo honig generate" }
    check@{ shape: hex, label: "cargo check" }
    fix@{ shape: rounded, label: "Fix your code" }
    done@{ shape: rounded, label: "Done" }
    description -- "edited" --> generate
    generate --> check
    check -- "compile errors" --> fix
    fix --> check
    check -- "it builds" --> done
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

## Add a response

Now add a `410` response to `getProduct`:

```yaml
{{#include ../manifests/tutorial/discontinued.yaml}}
```

Generate and build again:

```console
{{#include generated/tutorial/discontinued.console}}
```

This time the error is on the client side, in the `get` function that we saw in the last chapter. A `410` is no success, so it is a variant of `ops::get_product::ErrorResponse`, and the `match` needs an arm for it. Write it like the `NotFound` arm next to it.

Where does the name `Gone` come from? `410` has the reason phrase "Gone" in HTTP, just as `404` has "Not Found". A variant is always its status's reason phrase, spelled as Rust.

## You know the loop now

Edit the description, generate, fix the compile errors. That's all there is to it.

Next: [build values of the generated types](types.md), the first example. Each example runs one part as a program: pick the one you need.
