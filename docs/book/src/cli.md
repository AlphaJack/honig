# Command line

Look up what each `cargo honig` command and option does.

`cargo honig` has three commands. You'll use `generate` every day, `init` once per module and `validate` when a description misbehaves.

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

`cargo honig init <description>` adds the table of a module to your `Cargo.toml`. The module is `api` unless `--module` says otherwise. Then it prints the commands that your crate still needs:

```console
$ cargo honig init openapi.yaml
added [package.metadata.honig.api] to Cargo.toml, run these commands next:

cargo add honig@=x.y.z --features client,server,base64,idn,pkce,regress
cargo add serde --features derive
cargo add serde_json
cargo honig generate
```

`init` writes only the table. To add a second module, pass `--module`:

```console
$ cargo honig init shipping.yaml --module shipping
```

`init` stops when `Cargo.toml` already has the table of that module.

## `generate`

`cargo honig generate` writes every module of your `Cargo.toml`.

| Argument | Effect |
|---|---|
| `generate billing` | Writes only the module `billing`. |
| `generate --package shop` | Writes only the modules of the workspace member `shop`. |
| `generate --check` | Writes nothing. See [`generate --check`](#generate---check). |

`generate` looks after your dependencies too. It stops with code 2 when the `honig` dependency lacks a feature or has another version than the generator. You don't have to work out the fix: the message ends with the command to paste.

```console
$ cargo honig generate
error: Cargo.toml: the honig dependency lacks the features that generated code needs. Run:

cargo add honig --features regress
```

```console
$ cargo honig generate
error: Cargo.toml: the honig dependency requires `^0.0.2`, generated code needs `=x.y.z`. Run:

cargo add honig@=x.y.z
```

After a successful run `generate` prints hints for what your crate still lacks, such as the `pub mod api;` line. Missing dependencies come last, as `cargo add` lines to paste.

### `generate --check`

`cargo honig generate --check` fails when a module is stale: when it differs from what `generate` would write. Run it in CI, and nobody can merge a description without its code:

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

`cargo honig validate` checks a description against its own OpenAPI version and prints each problem:

```console
$ cargo honig validate openapi.yaml
ok: openapi.yaml
$ cargo honig validate broken.yaml
error: /info: missing field `version`
```

Each diagnostic starts with a JSON pointer into the document, so you know where to look.

| Argument | Validates |
|---|---|
| A file | That description. |
| A module | The descriptions of that module. |
| None | The descriptions of every module. |

`generate` fails on the same errors. Warnings don't stop `generate`.

## Options

Two options work with every command: `--manifest <PATH>` selects another `Cargo.toml`, and `--quiet` prints only errors.

`--deny-warnings` is an option of `validate` and `generate`. It makes them fail on a warning as on an error, which is handy in CI. [OpenAPI upgrades](upgrading.md) lists the warnings that `--quiet` hides during an upgrade.

Next: [descriptions and modules](project.md).
