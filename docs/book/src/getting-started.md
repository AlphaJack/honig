# Getting started

This page adds honig to a crate. You need an OpenAPI description and a Rust crate.

## Install

{{#include ../../../README.md:install}}

## Add honig to your crate

{{#include ../../../README.md:getting-started}}

`init` prints the next steps. For a description with a `pattern` the output is:

```console
$ cargo honig init openapi.yaml
added [package.metadata.honig.api] to Cargo.toml
next: cargo add honig@=x.y.z -F client,server,regress
next: cargo add serde -F derive
next: cargo add serde_json
next: cargo honig generate
```

`x.y.z` is the version of your generator. [Command line](cli.md) describes each command.

Next: [write the server](tutorial-server.md).

## Update honig

{{#include ../../../README.md:upgrade}}
