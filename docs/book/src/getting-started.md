# Getting started

This page shows how to add Honig to your project. You need:

- An OpenAPI description.
- A Rust crate of edition 2021 or 2024.
- Rust 1.91 or newer.
- An async runtime such as tokio for a server or an async client. The blocking client needs none.

## Install

{{#include ../../../README.md:install}}

## Add Honig to your crate

{{#include ../../../README.md:getting-started}}

[Command line](cli.md) describes each command.

## Add an HTTP library

The generated code sends and serves through an adapter of your choice. `init` does not choose one. The tutorial serves with axum and sends with reqwest:

```sh
cargo add honig -F axum,reqwest
cargo add axum
cargo add tokio -F macros,rt-multi-thread
cargo add reqwest
```

The `reqwest` line gives the client its TLS library, for `https` URLs. [Adapters](adapters.md) lists the other libraries.

Next: [write the server](tutorial-server.md). The tutorial reads through a finished crate that was set up with these steps.

## Update Honig

{{#include ../../../README.md:upgrade}}

The pin is exact. So every update of Honig has these steps, also a patch release.
