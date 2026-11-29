# Find the client behind a proxy

Behind a reverse proxy every connection comes from the proxy. So `honig::peer` and the wide event show the address of the proxy, which is rarely what you want. The proxy writes the address that it saw into `X-Forwarded-For`.

Why doesn't Honig just use that header? Because a client can send the header too. Only you know which proxies to trust. So a layer of yours decides, and attaches the address that it found as `honig::ClientAddr`. From then on `peer` returns that address:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:proxy}}
```

The layer goes outside the server, so the address is there when your `verify_` methods and your operation layers run.

Here's what `peer` returns with this layer:

| Request | Address that `peer` returns |
|---|---|
| From the proxy with `X-Forwarded-For: 1.2.3.4, 203.0.113.7` | `203.0.113.7`. The proxy appended it. `1.2.3.4` is what the client claimed. |
| From any other address with `X-Forwarded-For: 1.2.3.4` | The address of the connection. The header counts for nothing. |
