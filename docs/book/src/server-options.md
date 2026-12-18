# Server options

Change the server's body limit, or let a layer outside it answer in the description's error schema.

`api::Server::new(api)` returns the server. The defaults are fine to start with. These methods change them.

The server shares your `Api` across requests in an `Arc`. When code outside the server needs the same state, pass an `Arc` and keep a clone: `api::Server::new(Arc::clone(&shop))`.

{{#include generated/server-options.md}}

Two more methods have pages of their own: `operation_layer` in [Add a timeout, a rate limit and CORS](layers.md), and `into_service` in [Plug in your HTTP library](adapters.md).

Next: [performance](performance.md).
