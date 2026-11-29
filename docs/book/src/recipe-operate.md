# Add a health route and stop gracefully

A load balancer asks a route such as `/healthz` whether the server runs. The route needs no API key and is no part of the API. Add it to the axum `Router` next to the generated routes.

`with_graceful_shutdown` of axum stops the server when its future resolves. The server then accepts no new connection and lets the open requests finish:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:operate}}
```

Pass `tokio::signal::ctrl_c` or the signal of your platform as `stop`.
