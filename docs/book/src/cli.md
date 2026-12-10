# Command line

Look up what each `cargo honig` command and option does.

You'll use `generate` every day, `init` once per module and `validate` when a description misbehaves.

```text
{{#include generated/cli-help.txt}}
```

Every command exits with one of these codes:

| Exit code | Meaning |
|---|---|
| 0 | Success |
| 1 | The description or the generated code is wrong |
| 2 | The command line or a file around the description is wrong, such as `Cargo.toml` |

## `init`

`cargo honig init <description>` adds the table of a module to your `Cargo.toml`. The module is `api` unless `--module` says otherwise. Then it prints the commands that your crate still needs:

```console
{{#include generated/cli/init.console}}
```

`init` writes only the table. To add a second module, pass `--module`:

```console
{{#include generated/cli/init-module.console}}
```

`init` stops when `Cargo.toml` already has the table of that module.

## `generate`

`cargo honig generate` writes every module of your `Cargo.toml`.

| Argument | Effect |
|---|---|
| `generate billing` | Writes only the module `billing` |
| `generate --package shop` | Writes only the modules of the workspace member `shop` |
| `generate --check` | Writes nothing; see [`generate --check`](#generate---check) |

`generate` looks after your dependencies too. It stops with code 2 when the `honig` dependency lacks a feature or has another version than the generator. You don't have to work out the fix: the message ends with the command to paste, as [Troubleshooting](troubleshooting.md#the-honig-dependency-lacks-features) shows.

After a successful run `generate` prints hints for what your crate still lacks, such as the `pub mod api;` line. Missing dependencies come last, as `cargo add` lines to paste.

### The files of a module

`generate` writes these files into the directory of each module:

{{#include generated/module-files.md}}

Every file starts with `// @generated`. Don't edit the files: your edits would be gone after the next run. Change the description and run `cargo honig generate` instead. The files are declared `#[rustfmt::skip]`, so `cargo fmt --check` leaves them alone.

### `generate --check`

`cargo honig generate --check` fails when a module is stale: when it differs from what `generate` would write. Run it in CI, and nobody can merge a description without its code. [Troubleshooting](troubleshooting.md#the-generated-code-is-stale) shows its message.

## `validate`

`cargo honig validate` checks a description against its own OpenAPI version and prints each problem:

```console
{{#include generated/cli/validate.console}}
```

Each diagnostic starts with a JSON pointer into the document, so you know where to look.

| Argument | Validation target |
|---|---|
| A file | The description in the file |
| A module | Every description of the module |
| None | Every description of every module |

`generate` fails on the same errors. Warnings don't stop `generate`.

## Options

`--manifest-path <PATH>` selects another `Cargo.toml`, and `--quiet` prints only errors. Both work with every command.

`--deny-warnings` is an option of `validate` and `generate`. It makes them fail on a warning as on an error, which is handy in CI. [OpenAPI upgrades](upgrading.md) lists the warnings that `--quiet` hides during an upgrade.

Next: [descriptions and modules](project.md).
