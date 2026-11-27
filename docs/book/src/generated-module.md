# Generated module

`cargo honig generate` writes these files into the directory of the module:

{{#include generated/module-files.md}}

Every file starts with `// @generated`. Do not edit the files. Change the description and run `cargo honig generate`.

The files are declared `#[rustfmt::skip]`, so `cargo fmt --check` accepts them as generated.
