# Introduction

<img src="assets/favicon.svg" alt="a dripping honeycomb cell" width="64" height="64" align="right">

{{#include ../../../README.md:lead}}

Here is a taste. The server of a small honey shop answers `getProduct` with this handler, and the tutorial explains every name in it. `ops` holds one module per operation, and its `Response` enum has one variant per response that the description declares:

```rust
{{#include ../../../examples/shop/src/internal.rs:get-product}}
```

Its client calls the same operation and matches the same enum:

```rust
{{#include ../../../examples/shop/src/cli.rs:get}}
```

## How it fits together

```mermaid
flowchart LR
    description["openapi.yaml"] -- "cargo honig generate" --> module
    subgraph module["The generated module"]
        types["Types"]
        client["Client"]
        api["Api trait"]
    end
    client --> calls["Your calls"]
    api --> handlers["Your handlers"]
```

You run `cargo honig generate` and get one Rust module with three parts:

| Part | What it gives you |
|---|---|
| Types | One Rust type per OpenAPI schema. A constraint such as a `pattern` is part of the type, so an invalid value can't exist. |
| `Client` | One method per operation. Each method returns an enum with one variant per declared response. |
| `Api` | A trait with one method per operation. You implement it, and that's your server. |

You never edit the module. You write the handlers and the calls. Honig does the rest: it routes, decodes and parses every request. It asks your code who a credential belongs to. It writes the error responses.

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
- **Got a task in mind?** Each guide explains one part. Each recipe combines parts into a whole setup.
- **Looking something up?** The reference lists every command, setting, feature and format.
