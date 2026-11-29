<!-- Generated from src/settings.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Setting | Required | Default | What it does |
|---|---|---|---|
| `descriptions` | yes |  | lists the descriptions relative to Cargo.toml, like ["openapi.yaml"] or ["openapi/*.yaml"] |
| `output` | no | `"src/<module>"` | sets the module directory |
| `mod_rs` | no | `true` | writes the root of the module as `<output>/mod.rs` when true and as `<output>.rs` when false |
| `client` | no | `true` | generates the client; a table sets allow_unknown_values = true |
| `server` | no | `true` | generates the server; a table sets allow_unimplemented = true |
| `operations` | no | `all operations` | lists the operationIds to generate |
| `tests` | no | `false` | generates a test that the description's examples decode |
| `keep_unknown_properties` | no | `false` | keeps the undeclared properties of an object without additionalProperties in a map |
| `overlays` | no | `[]` | applies Overlays (1.0 to 1.2) in order to the description |
| `formats` | no | `{}` | maps string formats to your own types, like { uuid = "crate::Id" } |
| `derives` | no | `{}` | adds derives to every type or to one type by Rust name, like { "*" = ["Hash"] } |
