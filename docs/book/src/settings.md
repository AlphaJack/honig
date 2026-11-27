# Settings

Each table `[package.metadata.honig.<module>]` of `Cargo.toml` sets what honig generates into one module:

{{#include generated/settings.md}}

`client` and `server` each accept `true`, `false` or a table:

| Table | Effect |
|---|---|
| `client = { allow_unknown_values = true }` | Responses accept values that the description does not list. See [Types](types.md#values-that-the-description-does-not-list). |
| `server = { allow_unimplemented = true }` | A method that you do not write answers `501`. |

The `[package.metadata.honig.<module>.derives]` table is explained in [Your own types](types-custom.md). [Descriptions and modules](project.md) shows the settings in use.
