# Layers

Add timeouts, limits, authentication or logging around your handlers.

Honig uses tower layers as they are. The one new idea is where a layer goes: inside the server or outside it.

## Choose where a layer goes

```mermaid
flowchart LR
    request(["Request"]) --> outside
    subgraph outside["Outside: Router::layer"]
        subgraph server["The Honig server"]
            routing["Routing and credentials"] --> inside
            subgraph inside["Inside: operation_layer"]
                handler["Your handler"]
            end
        end
    end
```

`Server::operation_layer` adds a tower layer inside the server, between routing and the operations. `Router::layer` of axum adds one outside.

{{#include generated/operation-layer.md:5:}}

A rule of thumb: if the layer needs to know the operation or the sender, it goes inside. If it must see every request, it goes outside.

## Read the operation in a layer

An operation layer runs after routing and the credentials. Its request is an `api::OperationRequest<Shop>`, where `Shop` is your type that implements `Api`. It carries what the server found, and it dereferences to the HTTP request:

| You want | Call | See |
|---|---|---|
| The operation | `req.operation()` | [Limit the request rate](#limit-the-request-rate) |
| The credentials that the request presented | `api::server::credentials(&req)` | [Credentials in a layer](authentication.md#read-credentials-in-a-layer) |
| What your `verify_` methods returned | `req.verified()` | [Optional credentials](authentication.md#make-a-credential-optional) |
| A field in the wide event | `tracing::info!(tenant)` | [Observability](observability.md#add-your-own-fields) |
| The address of the client | `honig::peer(req.extensions())` | [Find the client behind a proxy](#find-the-client-behind-a-proxy) |
| The body, before the operation decodes it | `honig::read_body(&mut req).await` | [Verify a signature over the body](authentication.md#verify-a-signature-over-the-body) |

A layer outside the server finds none of these: it runs before routing.

## Build the router

One function builds the whole router of the catalog. Each layer is a named function next to the line that adds it:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:router}}
```

The sections below go through its layers.

## Add a timeout or a limit

A layer inside the server answers in the error schema of your description. A timeout, load shedding and a concurrency limit answer `503`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:inside}}
```

## Limit the request rate

OpenAPI can't express a rate limit. Add one with a `FilterLayer` of tower. It runs before the body is consumed, and an `ApiError` that it returns goes out in the error schema. Inside the server a layer knows its operation: `req.operation()` returns the generated `ops::Operation` enum, so a write can cost more than a query:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:rate-limit}}
```

The `match` lists every operation, so a new operation stops this code compiling until you decide its cost.

The counts live behind a small trait. Several replicas of the server need a store that they share:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:store}}
```

## Write a layer for any API

A layer for several Honig servers can't mention the `ops::Operation` of one API. Make it generic over the `honig::Operation` trait, which every generated enum implements. `name()` gives a label such as `get_product`, and `route()` gives the path template.

The service of such a layer accepts `honig::OperationRequest<O, V>`: `O` is the `Operation` of the API and `V` what its `verify_` methods return. The generated `api::OperationRequest<Shop>` is that type for one API. Here `MapRequestLayer` of tower is the layer:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:any-api}}
```

## Add layers outside the server

A layer outside the server sees every request, also those of the routes beside the API. CORS goes there, and a limit that covers every route:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:outside}}
```

## Map the errors of outer layers

A layer outside the server that fails with an error writes no answer, such as a full queue. The `HandleErrorLayer` of axum catches the error, and `errors()` builds the answer in the error schema of your description. A client then decodes it as its typed error:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:outer-error}}
```

## Find the client behind a proxy

Behind a reverse proxy every connection comes from the proxy, so `honig::peer` returns the address of the proxy. The proxy writes the address that it saw into `X-Forwarded-For`. A client can send that header too, so only you know which proxies to trust. A layer of yours decides and attaches the address that it found as `honig::ClientAddr`. From then on `peer` returns that address:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:client-addr}}
```

The layer goes outside the server, so the address is there when your `verify_` methods and your operation layers run. Serve the router with `into_make_service_with_connect_info::<SocketAddr>()`, so that each request carries the address of its connection.

| Request | Address that `peer` returns |
|---|---|
| From the proxy with `X-Forwarded-For: 1.2.3.4, 203.0.113.7` | `203.0.113.7`. The proxy appended it. `1.2.3.4` is what the client claimed. |
| From any other address with `X-Forwarded-For: 1.2.3.4` | The address of the connection. The header counts for nothing. |

## Serve a WebSocket

OpenAPI can't describe a WebSocket, so Honig generates nothing for it. Serve it as a plain axum route beside the API. It shares the catalog with your handlers through one `Arc`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/websocket.rs:websocket}}
```

## Serve a web app next to the API

A single-page app and its API can share one port. The API answers under its base path, and every other path serves the app. [rust-embed](https://crates.io/crates/rust-embed) compiles the folder of the app into the binary:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:web-app}}
```

Next: [adapters](adapters.md).
