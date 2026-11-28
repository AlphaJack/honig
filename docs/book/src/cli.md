# Command line

```text
{{#include generated/cli-help.txt}}
```

Every command exits with one of these codes:

| Code | Meaning |
|---|---|
| 0 | Success. |
| 1 | The description or the generated code is wrong. |
| 2 | The command line or a file around the description is wrong, such as `Cargo.toml`. |

## `init`

`cargo honig init <description>` adds the table of a module to `Cargo.toml`. The module is `api` unless `--module` says another. It then prints the commands that your crate still needs:

```console
$ cargo honig init openapi.yaml
added [package.metadata.honig.api] to Cargo.toml, run these commands next:

cargo add honig@=x.y.z -F client,server,regress
cargo add serde -F derive
cargo add serde_json
cargo honig generate
```

`init` writes only the table. Add a second module with `--module`:

```console
$ cargo honig init supplier.yaml --module supplier
```

`init` stops when `Cargo.toml` already has the table of that module.

## `generate`

`cargo honig generate` writes every module of `Cargo.toml`.

| Argument | Effect |
|---|---|
| `generate billing` | Writes only the module `billing`. |
| `generate -p shop` | Writes only the modules of the workspace member `shop`. |
| `generate --check` | Writes nothing. See [`generate --check`](#generate---check). |

`generate` stops with code 2 when the `honig` dependency lacks a feature or has another version than the generator. The message contains the command that fixes it:

```console
$ cargo honig generate
error: Cargo.toml: the honig dependency lacks the features that generated code needs. Run `cargo add honig -F regress`
```

```console
$ cargo honig generate
error: Cargo.toml: the honig dependency requires `^0.0.2`, generated code needs `=x.y.z`. Run `cargo add honig@=x.y.z`
```

After a successful run `generate` prints hints for what your crate still lacks, such as the `pub mod api;` line. A crate without the `honig` dependency also gets its module, and the `cargo add honig` line as a hint.

### `generate --check`

`cargo honig generate --check` fails when a module is stale. A module is stale when it differs from what `generate` writes. Run it in CI:

```console
$ cargo honig generate --check
stale generated code in src/api:
  types.rs (changed)
  operations.rs (changed)
  client.rs (changed)
  server.rs (changed)
run `cargo honig generate`
```

## `validate`

`cargo honig validate` validates a description against its own OpenAPI version and prints each problem:

```console
$ cargo honig validate openapi.yaml
ok: openapi.yaml
$ cargo honig validate broken.yaml
error: /info: missing field `version`
```

Each diagnostic starts with a JSON pointer into the document.

| Argument | Validates |
|---|---|
| A file | That description. |
| A module | The descriptions of that module. |
| None | The descriptions of every module. |

`generate` fails on the same errors. Warnings do not stop `generate`.

## Options

Two options work with every command: `--manifest <PATH>` selects another `Cargo.toml`, and `--quiet` prints only errors.

`--deny-warnings` is an option of `validate` and `generate`. It makes them fail on a warning as on an error, so CI can refuse a warning. [OpenAPI upgrades](upgrading.md) lists the warnings that `--quiet` hides during an upgrade.
