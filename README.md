# honig

<!-- ANCHOR: lead -->
honig generates a Rust client and a Rust server from an OpenAPI description.

You write the description first. After each change to it, the compiler shows every place where your code must follow.

honig generates from OpenAPI 3.2. It upgrades a Swagger 2.0, OpenAPI 3.0 or OpenAPI 3.1 description to 3.2 first.
<!-- ANCHOR_END: lead -->

## Install

<!-- ANCHOR: install -->
honig installs as a pre-built binary with [cargo-binstall](https://github.com/cargo-bins/cargo-binstall):

```sh
cargo binstall cargo-honig
```
<!-- ANCHOR_END: install -->

## Getting started

<!-- ANCHOR: getting-started -->
These commands add honig to your crate:

```sh
cargo honig init path/to/openapi.yaml
cargo honig generate
```

`cargo honig init` adds the `[package.metadata.honig.api]` table to your `Cargo.toml`. It also prints the `cargo add` lines that your crate needs. Run them before `generate`. The `honig` line lists every feature that the description needs, such as `regress` for a `pattern`.

`cargo honig generate` writes the module to `src/api`. It never edits `Cargo.toml`. When the code needs a `honig` feature that is off, `generate` stops and prints the `cargo add` line that turns it on.

Then declare the module in `src/lib.rs` or `src/main.rs`:

```rust
pub mod api;
```
<!-- ANCHOR_END: getting-started -->

The book's [tutorial](https://alphajack.github.io/honig/tutorial-server.html) builds the server and the client of a small shop.

### Update the API

<!-- ANCHOR: update -->
Run `cargo honig generate` after every change to the description. Each place where your code must follow is then a compile error. A new operation is a missing method of your server. A new response is a missing match arm in the code that calls the client.

Run `cargo honig generate --check` in CI. It fails when the module does not match the description or the version of the generator.
<!-- ANCHOR_END: update -->

### Update honig

<!-- ANCHOR: upgrade -->
Install the new generator, then generate again:

```sh
cargo binstall cargo-honig
cargo honig generate
```

`generate` stops when the `honig` dependency is not the version of the generator. It prints the `cargo add` line that sets the version. Run that line and generate again. The two versions must match because the generated code calls internals of `honig` that change between versions.
<!-- ANCHOR_END: upgrade -->

## Full documentation

The [book](https://alphajack.github.io/honig) has a tutorial, guides, recipes and the reference.
