# Add a health route and stop gracefully

Two things that every deployed server needs, and neither is part of your API.

**A health route.** A load balancer asks a route such as `/healthz` whether the server runs. The route needs no API key. Add it to the axum `Router`, next to the generated routes.

**A graceful stop.** `with_graceful_shutdown` of axum stops the server when its future resolves. The server then accepts no new connection and lets the open requests finish.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:operate}}
```

Pass `tokio::signal::ctrl_c` or the signal of your platform as `stop`.
