# Add a timeout, a rate limit and CORS

Honig uses tower layers as they are. The one new idea is where a layer goes: inside the server or outside it. In this example we build the router of the shop's internal API with a timeout and a rate limit inside, and CORS, a limit on every request and the address of the client behind a proxy outside. Then we send it requests and print what each layer does.

## Run it

```console
{{#include generated/run/layers.console}}
```

## The program

The program sends requests to the router of the shop's module `layers`. The sections below show that module part by part.

```rust
{{#include ../../../examples/shop/examples/layers.rs}}
```

`request` and `shown` come from the shop's [`demo`](server.md#the-program) module.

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

`Server::operation_layer` adds a tower layer inside the server, between routing and the operations. A layer that wraps the server adds one outside, such as one that you add with `Router::layer` of axum.

{{#include generated/operation-layer.md:5:}}

A rule of thumb: if the layer needs to know the operation or the sender, it goes inside. If it must see every request, it goes outside. The shop's router puts each layer in its place:

```rust
{{#include ../../../examples/shop/src/layers.rs:router}}
```

The router calls `server.errors()` before `server.into_service()`, which consumes the server. The layers outside keep the `errors` that it returns and answer in the same error schema as the operations.

## Read the operation in a layer

An operation layer runs after routing and the credentials. Its request, an `api::OperationRequest<Shop>`, carries what the server found and dereferences to the HTTP request. `rate_limit` reads the operation with `req.operation()` and the sender with `api::server::credentials(&req)`. The same request gives what your `verify_` methods returned ([Authentication](authentication.md#read-credentials-in-a-layer)), what a layer outside the server attached with `req.extensions()` and the body with `honig::read_body(&mut req).await`, before the operation decodes it ([Verify a signed request](authentication.md#verify-a-signed-request)). A `tracing::info!` in the layer adds a field to the request's [record](observability.md#add-your-own-fields).

A layer outside the server finds none of these: it runs before routing.

```rust
{{#include ../../../examples/shop/src/layers.rs:rate-limit}}
```

## How the layers answer

| Layer | Position | Failure response |
|---|---|---|
| `TimeoutLayer`, `LoadShed`, `ConcurrencyLimit` | `operation_layer` | `503` through `error_response` |
| A layer that returns `Err(api::ApiError)`, such as `rate_limit` | `operation_layer` | Its status and body, in the error schema; it runs before the body is consumed |
| A layer that fails nothing, such as CORS, compression or a request ID | Around the server | None; it wraps every answer of the server, also a `401` or a `404`: inside, CORS would miss them, and a browser would hide the error from your web app |
| A layer that writes its own answer, such as a fallback, a body limit or an IP guard | Around the server | The answer that the layer builds with `response` of `Server::errors()`, in the error schema |
| A layer that fails with an error and writes no answer, such as the full queue | Around the server | The answer of `outer_error`, in the error schema; `HandleErrorLayer` of axum passes it the error |

`rate_limit` matches on `req.operation()`, the generated `ops::Operation` enum, so a write can cost more than a query, and a new operation doesn't compile until you decide its cost.

```rust
{{#include ../../../examples/shop/src/layers.rs:outer-error}}
```

`count_by_operation` serves any Honig server: it is generic over the `honig::Operation` trait, which every generated enum implements. `name()` gives a label such as `get_product`, and `route()` gives the path template.

```rust
{{#include ../../../examples/shop/src/layers.rs:count-by-operation}}
```

## Find the client behind a proxy

Behind a reverse proxy every connection comes from the proxy, which writes the address that it saw into `X-Forwarded-For`. A client can send that header too, so only you know which proxies to trust. A layer of yours decides and inserts the address as an extension of its own type, which `req.extensions().get::<ClientIp>()` returns from then on.

The layer goes outside the server, so the address is there when your `verify_` methods and your operation layers run. Serve the router with `into_make_service_with_connect_info::<SocketAddr>()`, so that each request carries the address of its connection.

```rust
{{#include ../../../examples/shop/src/layers.rs:client-ip}}
```

| Request | `ClientIp` |
|---|---|
| From the proxy with `X-Forwarded-For: 1.2.3.4, 203.0.113.7` | `203.0.113.7`, the address that the proxy appended; `1.2.3.4` is only what the client claimed |
| From any other address with `X-Forwarded-For: 1.2.3.4` | The address of the connection, ignoring the header |

Next: [adapters](adapters.md).
