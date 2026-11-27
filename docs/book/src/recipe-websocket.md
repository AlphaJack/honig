# Serve a WebSocket

OpenAPI cannot describe a WebSocket, so honig generates nothing for it. Serve the WebSocket as a plain axum route next to the generated routes. Share state with the handlers through your own `Arc`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/websocket.rs:websocket}}
```
