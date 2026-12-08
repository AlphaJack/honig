# Getting started

In this chapter we add Honig to a crate of yours. It takes four steps, and Honig prints most of the commands for you. The tutorial after it uses a finished crate, the example shop, so you can follow it whether or not you did these steps.

Before we start, you need:

- An OpenAPI description.
- A Rust crate of edition 2024.
- Rust 1.91 or newer.
- An async runtime such as tokio, for a server or an async client. The blocking client needs none.

## Install

{{#include ../../../README.md:install}}

## Add Honig to your crate

{{#include ../../../README.md:getting-started}}

## Add an HTTP library

Honig doesn't choose your HTTP library. The generated code sends and serves through an adapter, and you pick it. In the tutorial we serve with axum and send with reqwest:

```sh
cargo add honig --features axum,reqwest
cargo add axum
cargo add tokio --features macros,rt-multi-thread
cargo add reqwest
```

Why the `reqwest` line? It gives the client its TLS library, which every `https` URL needs. You can swap either library for another one later.

That's it. Your crate is ready.

## Update Honig

{{#include ../../../README.md:upgrade}}

You do this for every update of Honig, even a patch release, because the version pin is exact.

Next: [write the server](tutorial-server.md) of a small honey shop.
