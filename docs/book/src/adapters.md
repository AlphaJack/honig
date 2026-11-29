# Adapters

An adapter connects the generated code to an HTTP library. Each adapter is a cargo feature of the `honig` dependency. [Cargo features](features.md) lists all of them.

| Task | Adapter |
|---|---|
| Serve with axum | `axum` feature: `into_router()` |
| Serve with hyper or another server | No feature: `into_service()` |
| Send requests with `reqwest` | `reqwest` feature: `ReqwestTransport` |
| Add retries and caching | `reqwest-middleware` feature: `ReqwestMiddlewareTransport`. See [Retries and caching](client-retries.md). |
| Send blocking requests | `ureq` feature: `UreqTransport` |
| Send requests from the browser | `gloo-net` feature: `GlooTransport`. See [Client](client.md#run-in-the-browser). |

Depend on the same major version of a library as Honig does. Otherwise cargo builds two copies of the library and their types do not match. `cargo tree -d` lists the libraries that are built twice.

## Serve with axum

`into_router()` returns a `Router` with one route per path template. Merge it next to your own routes or nest it under a prefix:

```rust
{{#include ../../../examples/shop/src/main.rs:server}}
```

A path that the description does not declare falls through to the fallback of the router. The default fallback answers a bare `404` with no body and no wide event. To answer such a path in the error schema and with a wide event, set the server itself as the fallback:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:axum-fallback}}
```

axum refuses to merge two routers that both have a fallback. Set the fallback once, on the router that you serve.

## Serve with hyper and other servers

`into_service()` returns a tower `Service` of `http` requests:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:hyper}}
```

## Send blocking requests

`UreqTransport` sends with ureq. `block_on` runs the call without an async runtime:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:ureq}}
```

## Test without a socket

The `into_service()` of a server is also a transport. The client then sends each request to the server in memory. A test of your handlers calls them through the client and needs no port:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:loopback}}
```

## Set timeouts and headers

`ReqwestTransport::new` uses a default `reqwest::Client`. Build your own client for a timeout, a proxy or a header on every request, and pass it to `with_client`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:timeout}}
```

## Write your own transport

A transport is any tower `Service` of `http` requests. Write a transport to send with another HTTP client. Wrap a transport with tower layers to change what it sends:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:transport}}
```

## TLS

TLS comes from your own dependency. `honig` depends on `reqwest` and `ureq` without their default features. Cargo adds the features that your crate turns on, and their default is rustls.

If your crate turns the default features off, add `rustls` or `native-tls`. Without one of them every `https` request fails.
