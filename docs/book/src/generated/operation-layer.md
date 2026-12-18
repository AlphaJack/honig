<!-- Generated from honig/src/server/service.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

Adds a tower layer between routing and the operations.

Each layer runs inside the ones added before it, so the first one added runs first, as with the
`ServiceBuilder` of tower. Pass one `ServiceBuilder` to read the order top to bottom.

A layer added here and a layer around the server differ:

| Layer | Scope | Available context | Error response | Typical uses |
|---|---|---|---|---|
| `operation_layer` | Requests whose operation was found and whose credentials passed, the handshake of a WebSocket included | The operation, the credentials and the `SecurityRequirement` alternative, in an `OperationRequest` | Through `error_response` | Limits per sender, permissions, signatures and timeouts |
| A layer around the server | Every request, also to unknown paths | No operation yet | The body that the layer writes, unless it builds it with `Server::errors` | CORS, compression and request IDs |
