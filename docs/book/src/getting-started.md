# Getting started

In this page we add Honig to a crate of yours. Honig prints most of the commands for you.
The tutorial after it uses a finished crate, the example shop, so you can follow it whether or not you did these steps.

Before we start, you need:

- An OpenAPI description.
- A Rust crate of edition 2024.
- Rust 1.91 or newer.
- An async runtime like tokio for a server or an async client.

## Install

{{#include ../../../README.md:install}}

## Add Honig to your crate

{{#include ../../../README.md:getting-started}}

## Add an HTTP library

Honig doesn't choose an HTTP library: the generated code serves or calls over an adapter of your choice.
Popular libraries are `axum` and `reqwest`:

```sh
cargo add honig --features server,reqwest
cargo add tokio --features macros,rt-multi-thread
cargo add axum
cargo add reqwest
```

## Update Honig

{{#include ../../../README.md:upgrade}}

Next: [write the server](tutorial-server.md) of a small honey shop.
