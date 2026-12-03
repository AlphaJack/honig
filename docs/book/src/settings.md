# Settings

Look up each setting that changes what Honig generates.

All settings of Honig live in your `Cargo.toml`. Each table `[package.metadata.honig.<module>]` sets what Honig generates into one module:

{{#include generated/settings.md}}

Some settings deserve more than one line. These pages explain them:

- `client` and `server` as a table: [Descriptions and modules](project.md#generate-only-the-client-or-only-the-server).
- `derives`: [Your own types](types-custom.md).
- `formats`: [String formats](types-formats.md#use-a-type-of-your-own).

Next: [Cargo features](features.md).
