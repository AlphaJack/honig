# Adapters

Honig doesn't bring its own HTTP stack. You probably have one already, and Honig plugs into it. An adapter connects the generated code to an HTTP library, and each adapter is a cargo feature of the `honig` dependency.

Find your task and turn on the feature:

| Task | Adapter |
|---|---|
| Serve with axum | `axum` feature: `into_router()` |
| Serve with hyper or another server | No feature: `into_service()` |
| Send requests with `reqwest` | `reqwest` feature: `ReqwestTransport` |
| Add retries and caching | `reqwest-middleware` feature: `ReqwestMiddlewareTransport`. See [Retries and caching](client-retries.md). |
| Send blocking requests | `ureq` feature: `UreqTransport` |
| Send requests from the browser | `gloo-net` feature: `GlooTransport`. See [Client](client.md#run-in-the-browser). |

[Cargo features](features.md) lists all of them.

> [!WARNING]
> Depend on the same major version of a library as Honig does. Otherwise cargo builds two copies of the library, and their types don't match. `cargo tree -d` lists the libraries that are built twice.

## Serve with axum

`into_router()` returns a `Router` with one route per path template. It's a normal axum router: merge it next to your own routes or nest it under a prefix.

```rust
{{#include ../../../examples/shop/src/main.rs:server}}
```

What about a path that the description doesn't declare? It falls through to the fallback of the router. The default fallback answers a bare `404` with no body and no wide event. If you'd like such a path answered in your error schema and with a wide event, set the server itself as the fallback:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:axum-fallback}}
```

axum refuses to merge two routers that both have a fallback. So set the fallback once, on the router that you serve.

## Serve with hyper and other servers

`into_service()` returns a tower `Service` of `http` requests. Anything that serves a tower service can serve it:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:hyper}}
```

## Send blocking requests

No async runtime in your program? `UreqTransport` sends with ureq, and `block_on` runs the call:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:ureq}}
```

## Test without a socket

Here's a trick that makes handler tests pleasant. The `into_service()` of a server is also a transport. Give it to a client, and the client sends each request to the server in memory. Your test calls the handlers through the real client and needs no port:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:loopback}}
```

## Set timeouts and headers

`ReqwestTransport::new` uses a default `reqwest::Client`. For a timeout, a proxy or a header on every request, build your own client and pass it to `with_client`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:timeout}}
```

## Write your own transport

A transport is any tower `Service` of `http` requests. That gives you two options. Write one to send with another HTTP client. Or wrap one with tower layers to change what it sends:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:transport}}
```

## TLS

TLS comes from your own dependency. `honig` depends on `reqwest` and `ureq` without their default features. Cargo adds the features that your crate turns on, and their default is rustls.

If your crate turns the default features off, add `rustls` or `native-tls` yourself. Without one of them every `https` request fails.
