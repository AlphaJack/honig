# Honig

[![Playground](https://img.shields.io/badge/Playground-654ff0?style=for-the-badge&logo=webassembly&logoColor=white)](https://alphajack.github.io/honig/playground/)
[![Book](https://img.shields.io/badge/Book-ffb000?style=for-the-badge&logo=mdbook&logoColor=black)](https://alphajack.github.io/honig/)

<img src="https://raw.githubusercontent.com/AlphaJack/honig/main/docs/book/src/assets/favicon.svg" alt="a dripping honeycomb cell" width="64" height="64" align="right">

<!-- ANCHOR: lead -->
Honig generates a typed Rust client and server from an OpenAPI description.

A hand-written client or server drifts from its description: a renamed field or a new status still compiles, then fails at run time. With Honig the description is the source. When it changes, the compiler points at every line of yours that has to follow. You write the description and your business logic, and Honig writes the API layer between them: routing, decoding, parsing and error responses.

You install two crates:

| Crate | Kind | What it does |
|---|---|---|
| `cargo-honig` | Binary | The command `cargo honig`. It generates a Rust module from your OpenAPI description. |
| `honig` | Library | A dependency of your crate. The generated module calls it for HTTP, routing, authentication and codecs. |

Is your description Swagger 2.0, OpenAPI 3.0 or OpenAPI 3.1? That works too. Honig upgrades it to 3.2 first.

Try it without installing anything: the [playground](https://alphajack.github.io/honig/playground/) generates the module from your description in the browser.
<!-- ANCHOR_END: lead -->

## Install

<!-- ANCHOR: install -->
Install Honig as a pre-built binary with [cargo-binstall](https://github.com/cargo-bins/cargo-binstall):

```sh
cargo binstall cargo-honig
```
<!-- ANCHOR_END: install -->

## Add Honig to your crate

<!-- ANCHOR: getting-started -->
1. Tell Honig where your description is. `init` adds a small table to your `Cargo.toml`:

   ```sh
   cargo honig init path/to/openapi.yaml
   ```

   `init` also prints the commands that your crate still needs. For a description with a `pattern` you'll see:

   ```console
   added [package.metadata.honig.api] to Cargo.toml, run these commands next:

   cargo add honig@=x.y.z --features client,server,regress
   cargo add serde --features derive
   cargo add serde_json
   cargo honig generate
   ```

   `x.y.z` is the version of your generator.

2. Run the printed `cargo add` lines. The `honig` line already lists every feature that your description needs, such as `regress` for a `pattern`.

3. Generate the module:

   ```sh
   cargo honig generate
   ```

   You now have the module in `src/api`. If the code needs a `honig` feature that is off, `generate` stops and prints the `cargo add` line that turns it on.

   Porting a large service? Add `server = { allow_unimplemented = true }` to `[package.metadata.honig.api]`, and each `Api` method that you haven't written yet answers `501 Not Implemented`.

4. Declare the module in your `src/lib.rs` or `src/main.rs`:

   ```rust
   pub mod api;
   ```
<!-- ANCHOR_END: getting-started -->

That's the whole setup. The book's [tutorial](https://alphajack.github.io/honig/tutorial-server.html) continues from here: it builds the server and the client of a small honey shop.

### Update the API

<!-- ANCHOR: update -->
Did the description change? Run `cargo honig generate` again. Every place where your code has to follow is now a compile error. A new operation is a missing method of your server. A new response is a missing match arm in the code that calls the client.

Add `cargo honig generate --check` to your CI. It fails when the module doesn't match the description or the version of the generator.
<!-- ANCHOR_END: update -->

### Update Honig

<!-- ANCHOR: upgrade -->
Install the new generator, then generate again:

```sh
cargo binstall cargo-honig
cargo honig generate
```

The generator and the `honig` dependency must have the same version. If they don't, `generate` stops and prints the `cargo add` line that sets the version. Run that line and generate again.
<!-- ANCHOR_END: upgrade -->

## Full documentation

The [book](https://alphajack.github.io/honig) has a tutorial, examples and the reference.
