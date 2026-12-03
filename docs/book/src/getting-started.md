# Getting started

Let's add Honig to a crate of yours. It's four commands, and Honig prints most of them for you.

Before we start, you need:

- An OpenAPI description.
- A Rust crate of edition 2024.
- Rust 1.91 or newer.
- An async runtime such as tokio, for a server or an async client. The blocking client needs none.

## Install

{{#include ../../../README.md:install}}

## Add Honig to your crate

{{#include ../../../README.md:getting-started}}

[Command line](cli.md) explains each command in detail.

## Add an HTTP library

Honig doesn't choose your HTTP library. The generated code sends and serves through an adapter, and you pick it. In the tutorial we serve with axum and send with reqwest:

```sh
cargo add honig -F axum,reqwest
cargo add axum
cargo add tokio -F macros,rt-multi-thread
cargo add reqwest
```

Why the `reqwest` line? It gives the client its TLS library, which every `https` URL needs. Prefer another library? [Adapters](adapters.md) lists your options.

That's it. Your crate is ready.

Next: [write the server](tutorial-server.md). The tutorial walks through a finished crate that was set up with exactly these steps.

## Update Honig

{{#include ../../../README.md:upgrade}}

You do this for every update of Honig, even a patch release, because the version pin is exact.

Next: [write the server](tutorial-server.md) of a small honey shop.
