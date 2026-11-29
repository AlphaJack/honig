# Layers

Timeouts, rate limits, CORS, compression: cross-cutting behaviour belongs in a layer, not in every handler. Honig speaks tower, so the layers that you know work as they are.

The only new idea is where a layer goes. There are two places, and picking the right one is most of the work.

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

## Add a timeout or a limit

A layer inside the server answers in the error schema of your description. Timeouts, load shedding and concurrency limits answer `503`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:inside}}
```

## Limit the request rate

OpenAPI can't express a rate limit, so this one is yours to add. A `FilterLayer` of tower is a good fit. The layer runs before the body is consumed, and the extensions of the request contain the operation and the sender. An `ApiError` that the layer returns goes out in the error schema:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:rate-limit}}
```

The counter keeps this example short. A real limiter counts per sender and per time window.

## Treat operations differently

Should writes be limited and queries not? Inside the server a layer knows which operation it's serving. `req.extensions().get::<api::Operation>()` returns the generated `api::Operation` enum, with one variant per operation:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:per-operation}}
```

The `match` lists every operation on purpose. When you add an operation to the description, this code stops compiling until you decide its limit.

The same enum appears in three other places: `Rejection::operation` in `error_response`, `Context::operation` in a handler and the `operation` field of the wide event.

## Write a layer for any API

Are you writing a layer for several Honig servers, such as a metrics layer for your whole company? Then it can't mention the `api::Operation` of one API. Make it generic over the `honig::Operation` trait, which every generated enum implements. `name()` gives a label such as `get_product`, and `route()` gives the path template.

The service of such a layer accepts `honig::Request`, the type that the generated module re-exports as `api::Request`. Here `MapRequestLayer` of tower is the layer:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:any-api}}
```

## Add layers outside the server

tower-http layers such as CORS go outside the server. One thing to watch: a layer outside that answers by itself writes its own body. Give it `errors()`, and it answers in the error schema of your description instead:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:outside}}
```

Two recipes continue from here: [Order a middleware stack](recipe-stack.md) and [Map the errors of outer layers](recipe-outer-errors.md).
