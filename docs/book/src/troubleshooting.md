# Troubleshooting

Something doesn't work? Find your message or symptom below. Most fixes are one command.

## Generation errors

| Message | Cause | Fix |
|---|---|---|
| `the honig dependency is missing` | `generate --check` ran on a crate without the `honig` dependency. Plain `generate` writes the module and prints the line as a hint. | Run the `cargo add` line of the message. |
| `the honig dependency lacks the features that generated code needs` | The description uses something that needs a feature, such as a `pattern`. | Run the `cargo add honig -F ...` line of the message. |
| `the honig dependency requires ..., generated code needs ...` | The generator and the `honig` dependency have different versions. | Run the `cargo add honig@=...` line of the message. |
| `stale generated code in src/api` | The description, an overlay or the generator changed after the last `generate`. | Run `cargo honig generate` and commit the module. |
| `Cargo.toml already has [package.metadata.honig.api]` | `init` ran for a module that the crate already has. | Edit the table by hand, see [Settings](settings.md). For another module run `init` with `--module`. |

## Compile errors

These errors are Honig working as intended: the description changed, and the compiler shows you where your code has to follow.

| Message | Cause | Fix |
|---|---|---|
| `not all trait items implemented` on your `impl api::Api` | The description has a new operation, a new security scheme or an error body that needs `error_response`. | Write the missing method. See [Change the API](tutorial-change.md). |
| `non-exhaustive patterns` on a `Response` | The description has a new response. | Add the match arm. |
| `recursion limit reached while expanding $crate::object!` | A struct has about as many fields as the `recursion_limit` of the crate, which is 128 by default. | Raise the limit on the first line of the crate root (`src/lib.rs` or `src/main.rs`): `#![recursion_limit = "256"]`. Don't put it in the generated module. |

## Runtime issues

| Issue | Cause | Fix |
|---|---|---|
| Every `https` request fails. | Your crate turned the default features of `reqwest` or `ureq` off, so no TLS library is compiled. | Add `rustls` or `native-tls`. See [Adapters](adapters.md#tls). |
| The binary stops with an illegal instruction. | It was built with `target-cpu=native` and runs on an older CPU. | Target the oldest CPU that you deploy to. See [Performance](performance.md#turn-on-simd-for-large-bodies). |
| axum panics when it merges two routers. | Both routers have a fallback. | Set the fallback once, on the router that you serve. See [Adapters](adapters.md#serve-with-axum). |
| An unknown path gets a bare `404` with no body. | Under `into_router` the path fell through to the default fallback of the router. | Set the server as the fallback. See [Adapters](adapters.md#serve-with-axum). |
| A loop over a stream of events never ends. | The stream reconnects when the connection ends. | Call `no_reconnect` or `max_retries` on the stream. See [Streams](client-streams.md#reconnect-a-stream-of-events). |
