# Server options

Change the server's body limit, or let a layer outside it answer in the description's error schema.

`api::Server::new(api)` returns the server. The defaults are fine to start with. These methods change them.

{{#include generated/server-options.md}}

Two more methods have pages of their own: `operation_layer` in [Layers](layers.md), and `into_service` in [Adapters](adapters.md).

Next: [performance](performance.md).
