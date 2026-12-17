<!-- Generated from src/emit/rust.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| File | Contents |
|---|---|
| `mod.rs` | The root of the module, or `<output>.rs` with `mod_rs = false`; it declares the other files and re-exports the items of Honig that the generated signatures refer to, the server and the client |
| `types.rs` | The schemas of the description as Rust types: structs, enums and newtypes |
| `operations.rs` | One module per operation with its `Params`, its `Response` enum and their body types |
| `channels.rs` | With text or binary messages on an AsyncAPI channel: their enums, and the functions that turn them into frames and back |
| `server.rs` | The `Api` trait with one method per operation, the router and the `Server` of this API |
| `client.rs` | The `Client` with one method per operation, and the `WebhookClient` when the description has webhooks |
| `tests.rs` | With `tests = true`: a test that decodes each example of the description into its type |
