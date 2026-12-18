# Troubleshooting

Something doesn't work? Find your message or symptom below.

## Generation errors

Each message below is what `cargo honig` prints.

### A dependency is missing

```console
{{#include generated/cli/generate-missing.console}}
```

`generate --check` ran on a crate without the `honig` dependency. Plain `generate` writes the module and prints the lines as a hint. A crate that has `honig` but lacks `serde`, or `serde_json` where generated code uses it, gets this error from `generate` too, and nothing is written. Run the `cargo add` lines of the message.

### The `honig` dependency lacks features

```console
{{#include generated/cli/generate-features.console}}
```

The description uses something that needs a feature, such as a `pattern`. Run the `cargo add` line of the message.

### The `honig` dependency has another version

```console
{{#include generated/cli/generate-version.console}}
```

The generator and the `honig` dependency have different versions. Run the `cargo add` line of the message.

### The generated code is stale

```console
{{#include generated/cli/check.console}}
```

The description, an overlay or the generator changed after the last `generate`. Run `cargo honig generate` and commit the module.

### The module already exists

```console
{{#include generated/cli/init-again.console}}
```

`init` ran for a module that the crate already has. Edit the table by hand, see [Settings](settings.md). For another module run `init` with `--module`.

## Compile errors

These errors are Honig working as intended: the description changed, and the compiler shows you where your code has to follow.

| Message | Cause | Fix |
|---|---|---|
| `not all trait items implemented` on your `impl api::Api` | The description has a new operation, a new security scheme or an error body that needs `error_response` | Write the missing method; see [Change the API](tutorial-change.md) |
| `non-exhaustive patterns` on a `Response` | The description has a new response | Add the match arm |

## Runtime issues

| Symptom | Cause | Fix |
|---|---|---|
| Every `https` request fails | Your crate turned the default features of `reqwest` or `ureq` off, so no TLS library is compiled | Add `rustls` or `native-tls`; see [Turn on TLS](adapters.md#turn-on-tls) |
| The binary stops with an illegal instruction | It was built with `target-cpu=native` and runs on an older CPU | Target the oldest CPU that you deploy to; see [Performance](performance.md#turn-on-the-simd-feature) |
| axum panics when it merges two routers | Both routers have a fallback | Set the fallback once, on the router that you serve; see [Serve with axum](adapters.md#serve-with-axum) |
| An unknown path gets a bare `404` with no body | The path is outside the base path of the API, so axum answered it | Make the server the fallback; see [Serve with axum](adapters.md#serve-with-axum) |
| A loop over a stream of events never ends | The stream reconnects when the connection ends | Call `no_reconnect` or `max_retries` on the stream; see [Server-sent events](streams.md#server-sent-events) |
