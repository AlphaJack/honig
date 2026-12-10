# Introduction

<img src="assets/favicon.svg" alt="a dripping honeycomb cell" width="64" height="64" align="right">

{{#include ../../../README.md:lead}}

Here is a preview of how code looks like with Honig.
The server of a small honey shop answers `GET /products/{productId}` with this handler method.
`ops` holds one module per operation, and its `Response` enum has one variant per response that the description declares (200 or 404).
The code you maintain yourself is the method body, in this case just a 4-line `match` over an already parsed `product_id`.

```rust
{{#include ../../../examples/shop/src/internal.rs:get-product}}
```

An hypothetical Rust client of the same shop, generated via Honig, would call the same endpoint and match the same response enum:

```rust
{{#include ../../../examples/shop/src/cli.rs:get}}
```

## How it fits together

A mental map of how Honig works:

```mermaid
flowchart LR
    descriptions@{ shape: docs, label: "openapi/*.yaml" }
    overlays@{ shape: docs, label: "*.overlay.yaml" }
    generate@{ shape: hex, label: "cargo honig generate" }
    descriptions -- "merged" --> generate
    overlays -- "patch" --> generate
    generate --> generated
    subgraph generated["src/api/"]
        types@{ shape: doc, label: "types.rs" }
        operations@{ shape: doc, label: "operations.rs" }
        client@{ shape: doc, label: "client.rs" }
        api@{ shape: doc, label: "server.rs<br/>(Api trait)" }
        tests@{ shape: doc, label: "tests.rs<br/>(documented examples)" }
    end
    subgraph hand_written["src/"]
        calls@{ shape: rounded, label: "Your calls" }
        handlers@{ shape: rounded, label: "Your implementation" }
    end
    client --> calls
    api --> handlers
```

| Generated file | What it gives you |
|---|---|
| `types.rs` | One Rust type per OpenAPI schema. A constraint such as a `pattern` is part of the type, so an invalid value can't exist. |
| `operations.rs` | One module per operation, with its `Response` enum. The client and the server share it. |
| `client.rs` | The `Client` struct, with one method per operation. Each method returns an enum with one variant per declared response. |
| `server.rs` | The `Api` trait, with one method per operation. You implement this trait for a struct that holds your server state. |
| `tests.rs` | A test that every example in the description decodes into its type (optional). |

## The compiler has your back

Here's what the compiler reports after you change the description and generate again:

| You change the description | The compiler tells you |
|---|---|
| A new operation | Your `Api` lacks a method. |
| A new response | A `match` on the response lacks an arm. |
| A new required property | The code that builds the type lacks an argument. |
| A new security scheme | Your `Api` lacks a `verify_` method. |

[Change the API](tutorial-change.md) lets you see two of these errors yourself.

## Where to start

- **New to Honig?** Follow the tutorial from [Getting started](getting-started.md). We build the server and the client of a small honey shop together.
- **Got a task in mind?** Each example is one program that runs one part or a whole setup.
- **Looking something up?** The reference lists every command, setting, feature and format.
