# Serve a WebSocket

OpenAPI can't describe a WebSocket, so Honig generates nothing for it. That's no problem: serve the WebSocket as a plain axum route, next to the generated routes.

The interesting part is the state. Your WebSocket and your handlers want the same catalog. Keep it in an `Arc` and give one clone to each:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/websocket.rs:websocket}}
```
