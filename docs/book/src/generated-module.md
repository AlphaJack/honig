# Generated module

Find your way around the files that `generate` writes.

Curious what `cargo honig generate` puts in the directory of your module? These files:

{{#include generated/module-files.md}}

Every file starts with `// @generated`. Don't edit the files: your edits would be gone after the next run. Change the description and run `cargo honig generate` instead.

The files are declared `#[rustfmt::skip]`, so `cargo fmt --check` leaves them alone.

Next: [OpenAPI upgrades](upgrading.md).
