# Honig

<img src="https://raw.githubusercontent.com/AlphaJack/honig/main/docs/book/src/assets/favicon.svg" alt="a dripping honeycomb cell" width="64" height="64" align="right">

<!-- ANCHOR: lead -->
Honig is a code generator that turns an OpenAPI 3.2 description into a Rust client and server.

It comes as two crates:

| Crate | Kind | What it does |
|---|---|---|
| `cargo-honig` | Binary | The command `cargo honig`. It generates a Rust module from your OpenAPI description. |
| `honig` | Library | A dependency of your crate. The generated module calls it for HTTP, routing, authentication and codecs. |

You write the description first. After each change to it, the compiler shows every place where your code must follow.

Honig also accepts a Swagger 2.0, OpenAPI 3.0 or OpenAPI 3.1 description. It upgrades the description to 3.2 first.
<!-- ANCHOR_END: lead -->

## Install

<!-- ANCHOR: install -->
Install Honig as a pre-built binary with [cargo-binstall](https://github.com/cargo-bins/cargo-binstall):

```sh
cargo binstall cargo-honig
```
<!-- ANCHOR_END: install -->

## Getting started

<!-- ANCHOR: getting-started -->
1. Add the module table to your `Cargo.toml`:

   ```sh
   cargo honig init path/to/openapi.yaml
   ```

   `init` prints the commands that your crate still needs. For a description with a `pattern` the output is:

   ```console
   added [package.metadata.honig.api] to Cargo.toml, run these commands next:

   cargo add honig@=x.y.z -F client,server,regress
   cargo add serde -F derive
   cargo add serde_json
   cargo honig generate
   ```

   `x.y.z` is the version of your generator.

2. Run the printed `cargo add` lines. The `honig` line lists every feature that the description needs, such as `regress` for a `pattern`.

3. Generate the module:

   ```sh
   cargo honig generate
   ```

   `generate` writes the module to `src/api`. When the code needs a `honig` feature that is off, `generate` stops and prints the `cargo add` line that turns it on.

4. Declare the module in `src/lib.rs` or `src/main.rs`:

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

### Update Honig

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
