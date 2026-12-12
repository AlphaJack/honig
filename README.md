# Honig

[![Playground](https://img.shields.io/badge/Playground-654ff0?style=for-the-badge&logo=webassembly&logoColor=white)](https://alphajack.github.io/honig/playground/)
[![Book](https://img.shields.io/badge/Book-ffb000?style=for-the-badge&logo=mdbook&logoColor=black)](https://alphajack.github.io/honig/)
[![HTTP Arena](https://img.shields.io/endpoint?url=https://http-arena.com/badge/honig/h1.json&style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0ibm9uZSIgc3Ryb2tlPSIjZmZmIiBzdHJva2Utd2lkdGg9IjIuMiIgc3Ryb2tlLWxpbmVjYXA9InJvdW5kIj48cGF0aCBkPSJNNC42IDE5LjVhOS41IDkuNSAwIDEgMSAxNC44IDAiLz48cGF0aCBkPSJNMTIgMTVsNC41LTUuNSIvPjxjaXJjbGUgY3g9IjEyIiBjeT0iMTUiIHI9IjEuNiIgZmlsbD0iI2ZmZiIvPjwvc3ZnPgo=)](https://http-arena.com/#type=emerging,flagship&tuned=0)

<img src="https://raw.githubusercontent.com/AlphaJack/honig/main/docs/book/src/assets/favicon.svg" alt="a dripping honeycomb cell" width="64" height="64" align="right">

<!-- ANCHOR: lead -->
Honig generates a typed Rust client and server from an OpenAPI description.
It turns invisible API drift into visible compile errors.

It is meant for spec-driven workflows where you write the API description and your business logic, and Honig writes the boilerplate API layer between them: routing, decoding, parsing and error responses.

Honig supports all versions from Swagger 2.0 to OpenAPI 3.2 and comes in two crates:

- `cargo-honig`: a binary that you run through `cargo honig` to generates the API module in your Rust crate
- `honig`: a library that your generated module calls for common functions and macros.

You can also try it from your browser via the [playground](https://alphajack.github.io/honig/playground/).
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
1. Tell Honig where your description is. `init` adds a small table to your `Cargo.toml` and prints the commands that your crate still needs:

   ```console
   $ cargo honig init openapi.yaml
   added [package.metadata.honig.api] to Cargo.toml, run these commands next:

   cargo add honig@=x.y.z --features client,server,base64,idn,pkce,pattern
   cargo add serde --features derive
   cargo add serde_json
   cargo honig generate
   ```

   `x.y.z` is the version of your generator.

2. Run the printed `cargo add` lines. The `honig` line already lists every feature that your description needs, like `pattern` if you specified a regex pattern in your description.

3. Generate the module:

   ```sh
   cargo honig generate
   ```

   You now have the module in `src/api`. If the code needs a `honig` feature that is off, `generate` stops and prints the `cargo add` line that turns it on.

4. Declare the module in your `src/lib.rs` or `src/main.rs`:

   ```rust
   pub mod api;
   ```

> [!TIP]
> Porting a large service? Add `server = { allow_unimplemented = true }` to `[package.metadata.honig.api]`, and each `Api` method that you haven't written yet answers `501 Not Implemented`. Switch back to `server = true` when you need strict compliance.
<!-- ANCHOR_END: getting-started -->

That's the whole setup. The book's [tutorial](https://alphajack.github.io/honig/tutorial-server.html) continues from here: it builds the server and the client of a small honey shop.

### Update the API

<!-- ANCHOR: update -->
Did the description change? Run `cargo honig generate` again. Every place where your code has to follow is now a compile error. A new operation is a missing method of your server. A new response is a missing match arm in the code that calls the client.

You can add `cargo honig generate --check` to your CI, so it will fail when the module doesn't match the description or the version of the generator.
<!-- ANCHOR_END: update -->

### Update Honig

<!-- ANCHOR: upgrade -->
Install the new generator, then generate again:

```sh
cargo binstall cargo-honig
cargo honig generate
```

The generator and the `honig` dependency must have the same version. If they don't, `generate` stops and prints the `cargo add` line that sets the version.
<!-- ANCHOR_END: upgrade -->

## Prior art

Similar code generators:

- [NSwag](https://github.com/RicoSuter/NSwag) (c#)
- [oapi-codegen](https://github.com/oapi-codegen/oapi-codegen) (go)
- [ogen](https://ogen.dev/) (go)
- [Fabrikt](https://github.com/fabrikt-io/fabrikt) (kotlin)
- [oas3-gen](https://github.com/eklipse2k8/oas3-gen) (rust)
- [openapi-to-rust](https://github.com/gpu-cli/openapi-to-rust) (rust)
- [Swift OpenAPI Generator](https://github.com/apple/swift-openapi-generator) (swift)
- [Orval](https://orval.dev/) (typescript)
- [OpenAPI Generator](https://openapi-generator.tech/) (many languages)
