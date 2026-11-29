# Server options

`api::Server::new(api)` returns the server. The defaults are fine to start with. These methods change them.

{{#include generated/server-options.md}}

Two more methods have pages of their own: `operation_layer` in [Layers](layers.md), and `into_router` and `into_service` in [Adapters](adapters.md).
