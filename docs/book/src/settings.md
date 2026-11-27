# Settings

Each table `[package.metadata.honig.<module>]` of `Cargo.toml` sets what Honig generates into one module:

{{#include generated/settings.md}}

These pages explain the settings that need more than one line:

- `client` and `server` as a table: [Descriptions and modules](project.md#generate-only-the-client-or-only-the-server).
- `derives`: [Your own types](types-custom.md).
- `formats`: [String formats](types-formats.md#use-your-own-type-for-a-format).
