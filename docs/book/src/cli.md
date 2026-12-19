# Command line

Look up what each `cargo honig` command and option does.

You'll use `generate` every day, `init` once per module and `validate` when a description misbehaves.

```text
{{#include generated/cli-help.txt}}
```

## `init`

```text
{{#include generated/cli-help-init.txt}}
```

`cargo honig init <description>` prints the commands that your crate still needs:

```console
{{#include generated/cli/init.console}}
```

`init` writes only the table. To add a second module, pass `--module`:

```console
{{#include generated/cli/init-module.console}}
```

`init` stops when `Cargo.toml` already has the table of that module.

## `generate`

```text
{{#include generated/cli-help-generate.txt}}
```

`generate` looks after your dependencies too. It stops with code 2 when the `honig` dependency lacks a feature or has another version than the generator. You don't have to work out the fix: the message ends with the command to paste, as [Troubleshooting](troubleshooting.md#the-honig-dependency-lacks-features) shows.

After a successful run `generate` prints hints for what your crate still lacks, such as the `pub mod api;` line. Missing dependencies come last, as `cargo add` lines to paste.

### The files of a module

`generate` writes these files into the directory of each module:

{{#include generated/module-files.md}}

Every file starts with `// @generated`. Don't edit the files: your edits would be gone after the next run. Change the description and run `cargo honig generate` instead. The files are declared `#[rustfmt::skip]`, so `cargo fmt --check` leaves them alone.

### `generate --check`

Run `cargo honig generate --check` in CI, and nobody can merge a description without its code. [Troubleshooting](troubleshooting.md#the-generated-code-is-stale) shows its message.

## `validate`

```text
{{#include generated/cli-help-validate.txt}}
```

`cargo honig validate` prints each problem:

```console
{{#include generated/cli/validate.console}}
```

Each diagnostic starts with a JSON pointer into the document, so you know where to look.

`generate` fails on the same errors. Warnings don't stop `generate`.

## Options

`--deny-warnings` of `validate` and `generate` is handy in CI. [OpenAPI upgrades](upgrading.md) lists the warnings that `--quiet` hides during an upgrade.

Next: [descriptions and modules](project.md).
