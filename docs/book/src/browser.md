# Run the client in the browser

Use this when the client runs in a web page and not in a native program.

The same client runs in the browser. It compiles for `wasm32-unknown-unknown` and sends through `fetch`:

1. Add `gloo-net` for wasm32 only, and turn on the `gloo-net` feature of `honig`:

   ```sh
   cargo add gloo-net --features http --target 'cfg(target_arch = "wasm32")'
   cargo add honig --features gloo-net
   ```

2. Set `server = false` in the module table.
3. Build the client on `honig::browser::GlooTransport`. For a session cookie, call `with_<scheme>_from_transport()`: a browser rejects a `Cookie` header that code sets.

```rust
{{#include ../../../examples/shop/browser/src/lib.rs:cookie-from-transport}}
```

For another origin, also set the credentials mode of each request to `include` with the transport's `prepare`.

One catch: futures on wasm32 are not `Send`. If you write a transport service of your own, put `+ honig::MaybeSend` and not `+ Send` on its futures, and `+ honig::MaybeSync` and not `+ Sync` on what its clones share. It then compiles for both targets.

Next: [read a list page by page](pagination.md).
