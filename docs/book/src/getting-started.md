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

Next: [write the server](tutorial-server.md).

## Update Honig

{{#include ../../../README.md:upgrade}}
