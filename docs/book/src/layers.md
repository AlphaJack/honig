# Layers

A tower layer wraps the whole server or each operation. This page shows where each kind of layer goes.

## Choose where a layer goes

`Server::operation_layer` adds a tower layer inside the server, between routing and the operations. `Router::layer` of axum adds one outside.

{{#include generated/operation-layer.md:5:}}

## Add a timeout or a limit

A layer inside the server answers in the error schema of the description. Timeouts, load shedding and concurrency limits answer `503`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:inside}}
```

## Limit the request rate

OpenAPI cannot express a rate limit. Limit the rate with the `AsyncFilterLayer` of tower. The layer runs before the body is consumed. The extensions of the request contain the operation and the sender of the request. An `ApiError` that the layer returns goes out in the error schema:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:rate-limit}}
```

## Treat operations differently

`req.extensions().get::<api::Operation>()` returns the generated `api::Operation` enum. It has one variant per operation, so a `match` on it handles each operation separately:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:per-operation}}
```

The same enum appears in three other places: `Rejection::operation` in `error_response`, `Context::operation` in a handler and the `operation` field of the wide event.

## Write a layer for any API

A plain tower `Layer` fits every Honig server. Its service accepts `honig::Request`, the type that the generated module re-exports as `api::Request`. Such a layer does not behave differently per operation. It labels its counts, logs and traces with the operation.

It cannot mention your `api::Operation`, so it is generic over the `honig::Operation` trait that every generated enum implements. `name()` gives the label, such as `get_product`, and `route()` the path template. Here `MapRequestLayer` of tower is the layer:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:any-api}}
```

## Add layers outside the server

tower-http layers go outside the server. A layer outside that answers by itself can use `errors()` to answer in the error schema of the description:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:outside}}
```

Two recipes continue from here: [Order a middleware stack](recipe-stack.md) and [Map the errors of outer layers](recipe-outer-errors.md).
