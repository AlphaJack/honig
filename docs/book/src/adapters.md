# Plug in your HTTP library

An adapter connects the generated code to your HTTP library. Each adapter is a cargo feature of your `honig` dependency. If you have no library yet, serve with axum and send with `reqwest`:

| Task | Cargo feature | Entry point | Guide |
|---|---|---|---|
| Serve with axum | None | `into_service()` | |
| Serve with hyper or another server | None | `into_service()` | |
| Send async requests | `reqwest` | `ReqwestTransport` | |
| Send async requests with reqwest, with retries and caching | `reqwest-middleware` | `ReqwestMiddlewareTransport` | [Retry and cache the requests of a client](client-retries.md) |
| Send blocking requests | `ureq` | `UreqTransport` | |
| Send requests from the browser (WASM) | `gloo-net` | `GlooTransport` | [Run the client in the browser](browser.md) |

[Cargo features](features.md) lists all of them, and why your crate depends on the same major library version as Honig does.

In this example we serve the shop with axum beside a route of our own, call it with a `reqwest` client of our own that gives each request an ID, and call it again with ureq, without an async runtime.

## Run it

```console
{{#include generated/run/adapters.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/adapters.rs}}
```

`serve` comes from the shop's [`demo`](server.md#the-program) module.

## Serve with axum

`into_service()` returns a tower `Service`, an `honig::ApiService`. Give it its description's base path with `nest_service`, or make it the router's fallback to serve it at the root, as the program does. Routes of your own added with `.route(..)` still win over it. [`into_service`](https://docs.rs/honig/latest/honig/struct.Server.html#method.into_service) explains what answers a path that the description doesn't declare.

## Serve with hyper and other servers

`into_service()` returns a tower `Service` of `http` requests, which hyper serves through `hyper_util::service::TowerToHyperService`. Without axum, your accept loop does what `axum::serve` does:

- Stop on a signal and let the open requests finish.
- Accept again after an error of `accept`, such as too many open files, instead of stopping.
- Give each request the address of its connection as a `SocketAddr` extension, as `ConnectInfo` does under axum.
- Keep the connection of an upgrade: `serve_connection_with_upgrades` hands it over, and `honig::websocket::hyper::Handoff` around the service runs the WebSocket on it.

The accept loop of [Serve the API without a router](performance.md#serve-the-api-without-a-router) does all four:

```rust
{{#include ../../../examples/shop/examples/hyper.rs:accept}}
```

## Send blocking requests

`UreqTransport` sends with ureq, and [`block_on`](https://docs.rs/honig/latest/honig/fn.block_on.html) runs the call without an async runtime. Inside an async program, run it on its own thread, as the program does with `spawn_blocking`.

## Test without a socket

A server's `into_service()` is also a transport: `api::Client::new("", api::Server::new(Arc::clone(&shop)).into_service())` sends each request to the server in memory, so a test needs no port. The other examples in this book run that way.

To test code that calls the API, serve a stub: your own `Api` that returns the answers the test needs. Each answer is a variant of the operation's `Response`, so a stub can't answer what the description doesn't allow:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub}}
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub-end}}
```

The test builds the client on the stub and calls the code under test:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/stub.rs:stub-test}}
```

## Set timeouts and headers

`ReqwestTransport::new` uses a default `reqwest::Client`. For a timeout, a proxy or a user agent, build your own client and pass it to `with_client`, as `client` in the program does. A transport is any tower `Service` of `http` requests, so a tower layer around it adds a header to every request, such as the request ID that the server prints.

## Turn on TLS

TLS comes from your own `reqwest` or `ureq` dependency, whose default is rustls. [`ReqwestTransport`](https://docs.rs/honig/latest/honig/struct.ReqwestTransport.html) and [`UreqTransport`](https://docs.rs/honig/latest/honig/struct.UreqTransport.html) explain what a crate without their default features needs.

Next: [serve a web app on another site, behind a proxy](deploy.md).
