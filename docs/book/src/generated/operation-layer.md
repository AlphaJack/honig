<!-- Generated from honig/src/server/service.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

Adds a tower layer between routing and the operations.

Each layer runs inside the ones added before it, so the first one added runs first, as with the
`ServiceBuilder` of tower. Pass one `ServiceBuilder` to read the order top to bottom.

A layer added here and a layer on the axum `Router` that serves the server differ:

| | `operation_layer` | `Router::layer` of axum |
|---|---|---|
| Runs | After routing found the operation and its credentials passed | On every request, also to unknown paths |
| Knows | The operation, the credentials and the `SatisfiedSecurity` alternative, in an `OperationRequest` | No operation yet |
| Its errors | Go out in the error schema of the description | Go out with the body that the layer writes |
| Fits | Limits per sender, permissions, signatures and timeouts | CORS, compression and request IDs |
