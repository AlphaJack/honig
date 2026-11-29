# Layers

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

## What an operation layer can read

An operation layer runs after routing and the credentials, so the request already carries what the server found:

| You want | Call | See |
|---|---|---|
| The operation | `req.extensions().get::<api::Operation>()` | [Treat operations differently](#treat-operations-differently) |
| The credentials that the request presented | `api::server::credentials(&req)` | [Credentials in a layer](authentication.md#credentials-in-a-layer) |
| What your `verify_` methods returned | `req.extensions().get::<api::Passed<api::server::SchemeValue<Catalog>>>()` | [Limit anonymous requests](recipe-anonymous.md) |
| The wide event, to add a field | `req.extensions_mut().get_mut::<api::RequestEvent>()` | [Observability](observability.md#add-your-own-fields) |
| The address of the client | `honig::peer(req.extensions())` | [Find the client behind a proxy](recipe-proxy.md) |
| The body, before the operation decodes it | `honig::read_body(&mut req).await` | [Verify a signature over the body](authentication.md#verify-a-signature-over-the-body) |

A layer outside the server finds none of these: it runs before routing.

## Add a timeout or a limit

A layer inside the server answers in the error schema of your description. Timeouts, load shedding and concurrency limits answer `503`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:inside}}
```

## Limit the request rate

OpenAPI can't express a rate limit. Add one with a `FilterLayer` of tower. It runs before the body is consumed, and an `ApiError` that it returns goes out in the error schema:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:rate-limit}}
```

The counter keeps this example short. A real limiter counts per sender and per time window.

## Treat operations differently

Inside the server a layer knows its operation: `req.extensions().get::<api::Operation>()` returns the generated `api::Operation` enum, with one variant per operation:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:per-operation}}
```

The `match` lists every operation, so a new operation stops this code compiling until you decide its limit.

## Write a layer for any API

A layer for several Honig servers can't mention the `api::Operation` of one API. Make it generic over the `honig::Operation` trait, which every generated enum implements. `name()` gives a label such as `get_product`, and `route()` gives the path template.

The service of such a layer accepts `honig::Request`, the type that the generated module re-exports as `api::Request`. Here `MapRequestLayer` of tower is the layer:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:any-api}}
```

## Add layers outside the server

tower-http layers such as CORS go outside the server. A layer outside that answers by itself writes its own body. With `errors()` it answers in the error schema of your description:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:outside}}
```

Two recipes continue from here: [Order a middleware stack](recipe-stack.md) and [Map the errors of outer layers](recipe-outer-errors.md).
