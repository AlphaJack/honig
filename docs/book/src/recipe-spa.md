# Serve a web app next to the API

A single-page app and its API can share one port. The API answers under its base path. Every other path serves the app.

[rust-embed](https://crates.io/crates/rust-embed) compiles the folder of the app into the binary. So your server ships as one file:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:spa}}
```

One detail makes this setup safe. An unknown path under the base path of the API still gets the `404` of the API, in its error schema. So a client never receives the HTML of the app by mistake.
