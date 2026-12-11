<!-- Generated from src/settings.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Setting | Required | Default | Description |
|---|---|---|---|
| `descriptions` | Yes |  | Lists the descriptions relative to Cargo.toml, like ["openapi.yaml"] or ["openapi/*.yaml"] |
| `output` | No | `"src/<module>"` | Sets the module directory |
| `mod_rs` | No | `true` | Writes the root of the module as `<output>/mod.rs` when true and as `<output>.rs` when false |
| `client` | No | `true` | Generates the client; a table sets allow_unknown_values = true |
| `server` | No | `true` | Generates the server; a table sets allow_unimplemented = true |
| `operations` | No | `all operations` | Selects operations by operationId and by first tag, like { ids = ["getOrder"], tags = ["orders"] } |
| `tests` | No | `false` | Generates a test that the description's examples decode |
| `keep_unknown_properties` | No | `false` | Keeps the undeclared properties of an object without additionalProperties in a map |
| `overlays` | No | `[]` | Applies Overlays (1.0 to 1.2) in order to the description |
| `formats` | No | `{}` | Maps string formats to your own types, like { uuid = "crate::Id" } |
| `derives` | No | `{}` | Adds derives to every type or to one type by Rust name, like { "*" = ["Hash"] } |
