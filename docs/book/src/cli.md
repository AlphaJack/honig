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

`cargo honig init <description>` adds the table of the module `api` to `Cargo.toml`. It then prints the commands that your crate still needs:

```console
$ cargo honig init openapi.yaml
added [package.metadata.honig.api] to Cargo.toml
next: cargo add honig@=x.y.z -F client,server,regress
next: cargo add serde -F derive
next: cargo add serde_json
next: cargo honig generate
```

`init` writes only the table. It stops when `Cargo.toml` already has a `[package.metadata.honig]` table.

## `generate`

`cargo honig generate` writes every module of `Cargo.toml`. It never edits `Cargo.toml`.

| Argument | Effect |
|---|---|
| `generate billing` | Writes only the module `billing`. |
| `generate -p shop` | Writes only the modules of the workspace member `shop`. |
| `generate --check` | Writes nothing. Fails when a module is stale. |

`generate` stops with code 2 when the `honig` dependency does not fit the generated code. The message contains the command that fixes it:

```console
$ cargo honig generate
error: Cargo.toml: the honig dependency lacks the features that generated code needs. Run `cargo add honig -F regress`
```

```console
$ cargo honig generate
error: Cargo.toml: the honig dependency requires `^0.0.2`, generated code needs `=x.y.z`. Run `cargo add honig@=x.y.z`
```

After a successful run `generate` prints hints for what your crate still lacks, such as the `pub mod api;` line.

### `generate --check`

`cargo honig generate --check` writes nothing. It fails when a module is stale. A module is stale when it differs from what `generate` writes. Run it in CI:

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

`--manifest <PATH>` selects another `Cargo.toml`. `--quiet` prints only errors. [OpenAPI upgrades](upgrading.md) lists the warnings that `--quiet` hides during an upgrade.
