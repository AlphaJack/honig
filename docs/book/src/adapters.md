# Adapters

Pick the HTTP library that sends and serves your requests.

An adapter connects the generated code to your HTTP library. Each adapter is a cargo feature of the `honig` dependency. If you have no library yet, serve with axum and send with `reqwest`:

| Task | Adapter |
|---|---|
| Serve with axum | `into_service()` |
| Serve with hyper or another server | No feature: `into_service()` |
| Send requests with `reqwest` | `reqwest` feature: `ReqwestTransport` |
| Add retries and caching | `reqwest-middleware` feature: `ReqwestMiddlewareTransport`. See [Retries and caching](client-retries.md). |
| Send blocking requests | `ureq` feature: `UreqTransport` |
| Send requests from the browser | `gloo-net` feature: `GlooTransport`. See [Run the client in the browser](recipe-browser.md). |

[Cargo features](features.md) lists all of them.

Depend on the same major version of a library as Honig does. [Cargo features](features.md) explains why.

## Serve with axum

`into_service()` returns a tower `Service`, an `honig::ApiService`. Give it the base path of its description with `nest_service`. Routes of your own sit beside it, and a fallback of your own answers every other path. The tutorial's [`serve`](tutorial-server.md#serve-it) nests both APIs of the shop and adds a route for its metrics.

[`into_service`](https://docs.rs/honig/latest/honig/struct.Server.html#method.into_service) explains what answers a path that the description doesn't declare. To serve the API at the root, make it the fallback of the router. Routes of your own added with `.route(..)` still win over it:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:axum-fallback}}
```

## Serve with hyper and other servers

`into_service()` returns a tower `Service` of `http` requests:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:hyper}}
```

## Send blocking requests

`UreqTransport` sends with ureq, and [`block_on`](https://docs.rs/honig/latest/honig/fn.block_on.html) runs the call without an async runtime:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:ureq}}
```

## Test without a socket

The `into_service()` of a server is also a transport. A client built on it sends each request to the server in memory, so a test needs no port:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:loopback}}
```

To test code that calls the API, serve a stub: your own `Api` that returns the answers the test needs. Each answer is a variant of the operation's `Response`, so a stub can't answer what the description doesn't allow:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub}}
```

The test builds the client on the stub and calls the code under test:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub-test}}
```

## Set timeouts and headers

`ReqwestTransport::new` uses a default `reqwest::Client`. For a timeout, a proxy or a user agent, build your own client and pass it to `with_client`. A header on every request is a tower layer around the transport. Build the whole client in one function:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:client}}
```

A transport is any tower `Service` of `http` requests, so a tower layer wraps it. This one adds a request ID:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:request-id}}
```

The server then sees the header:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:client-call}}
```

## Turn on TLS

TLS comes from your own `reqwest` or `ureq` dependency, whose default is rustls. [`ReqwestTransport`](https://docs.rs/honig/latest/honig/struct.ReqwestTransport.html) and [`UreqTransport`](https://docs.rs/honig/latest/honig/struct.UreqTransport.html) explain what a crate without their default features needs.

Next: [deploy](deploy.md).
