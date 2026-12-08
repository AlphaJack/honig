# Adapters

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

In this example we serve the shop with axum beside a route of our own, call it with a `reqwest` client of our own that gives each request an ID, and call it again with ureq, without an async runtime.

## Run it

```console
$ cargo run --package shop --example adapters
server:   GET /health (none)
health:   ok
server:   POST /products (req-1)
created:  Acacia honey has the id 0
server:   GET /products (none)
blocking: 1 product
```

## The program

```rust
{{#include ../../../examples/shop/examples/adapters.rs}}
```

## Serve with axum

`into_service()` returns a tower `Service`, an `honig::ApiService`. Give it the base path of its description with `nest_service`, or make it the fallback of the router to serve it at the root, as the program does. Routes of your own added with `.route(..)` still win over it. [`into_service`](https://docs.rs/honig/latest/honig/struct.Server.html#method.into_service) explains what answers a path that the description doesn't declare.

## Serve with hyper and other servers

`into_service()` returns a tower `Service` of `http` requests:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:hyper}}
```

## Send blocking requests

`UreqTransport` sends with ureq, and [`block_on`](https://docs.rs/honig/latest/honig/fn.block_on.html) runs the call without an async runtime. Inside an async program, run it on a thread of its own, as the program does with `spawn_blocking`.

## Test without a socket

The `into_service()` of a server is also a transport: `api::Client::new("", server.into_service())` sends each request to the server in memory, so a test needs no port. The other examples of this book run that way.

To test code that calls the API, serve a stub: your own `Api` that returns the answers the test needs. Each answer is a variant of the operation's `Response`, so a stub can't answer what the description doesn't allow:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub}}
```

The test builds the client on the stub and calls the code under test:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub-test}}
```

## Set timeouts and headers

`ReqwestTransport::new` uses a default `reqwest::Client`. For a timeout, a proxy or a user agent, build your own client and pass it to `with_client`, as `client` in the program does. A transport is any tower `Service` of `http` requests, so a tower layer around it adds a header to every request, such as the request ID that the server prints.

## Turn on TLS

TLS comes from your own `reqwest` or `ureq` dependency, whose default is rustls. [`ReqwestTransport`](https://docs.rs/honig/latest/honig/struct.ReqwestTransport.html) and [`UreqTransport`](https://docs.rs/honig/latest/honig/struct.UreqTransport.html) explain what a crate without their default features needs.

Next: [deploy](deploy.md).
