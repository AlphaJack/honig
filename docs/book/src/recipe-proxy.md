# Find the client behind a proxy

Behind a reverse proxy every connection comes from the proxy. `honig::peer` and the wide event then give the address of the proxy. The proxy writes the address that it saw into `X-Forwarded-For`.

Honig trusts no such header by itself, because a client can send the header too. A layer of yours decides which proxies to trust. It attaches the address that it found as `honig::ClientAddr`. `peer` returns a `ClientAddr` before the address of the connection:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:proxy}}
```

The layer goes outside the server, so the address is there when your `verify_` methods and your operation layers run.

| Request | Address that `peer` returns |
|---|---|
| From the proxy with `X-Forwarded-For: 1.2.3.4, 203.0.113.7` | `203.0.113.7`. The proxy appended it. `1.2.3.4` is what the client claimed. |
| From any other address with `X-Forwarded-For: 1.2.3.4` | The address of the connection. The header counts for nothing. |
