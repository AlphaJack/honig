# Observability

When something goes wrong in production, you want one place to look. Honig gives you that: the server produces one wide event per request. A wide event is a single record with all the facts of the request. You send it to your logs from a layer.

## The wide event

The event contains these fields:

- the operation and the route
- the status and the duration
- the body sizes
- the security schemes and the scopes
- the kind of failure, when the request failed
- `panic`: the message of a handler that panicked

The [tutorial](tutorial-server.md#run-it) shows an event as JSON.

About that last field: when a handler panics, the server answers `500` in your error schema. The response doesn't contain the panic message. Your logs do.

Under `into_router` a path that the description doesn't declare produces an event only with [the server as the fallback](adapters.md#serve-with-axum).

## Send the event to your logs

The server puts the event in the extensions of the response. A layer outside the server picks it up there and sends it wherever you like. The server of the tutorial prints one JSON line per request:

```rust
{{#include ../../../examples/shop/src/main.rs:log}}
```

`TraceLayer::on_response` of tower-http works in the same way.

## Add your own fields

Which tenant was it? Which plan? You can add your own facts to the event:

| Where | Call |
|---|---|
| An operation layer | The `api::RequestEvent` in the extensions of the request, then `event.set(key, value)` |
| A handler | `ctx.event.set(key, value)` |

A key is a `honig::EventKey`. Declare it as a constant. A key with the name of a built-in field then fails to compile, so you can't overwrite one by accident:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:event-field}}
```

Add the layer with `operation_layer(tower::util::MapRequestLayer::new(with_tenant))`. It must be an operation layer: a layer outside the server finds no event in the request, because the server creates the event after routing.

## Tracing

Prefer spans? With the `tracing` feature each request runs in a span. The span wraps your layers and your handler. It follows the HTTP server conventions of OpenTelemetry: `otel.name`, `http.route` and `http.response.status_code`. Export the spans with `tracing-opentelemetry`.

## Trace context

The `tracing-opentelemetry` feature connects your services into one trace with W3C Trace Context:

- **Server.** The span of a request continues the trace that its `traceparent` header identifies.
- **Client.** Each request carries the `traceparent` and `tracestate` of the current span. A request that already has a `traceparent` keeps it.

Spans join a trace only after a `tracing-opentelemetry` layer exports them:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:trace-context}}
```

> [!WARNING]
> Depend on the same versions of `opentelemetry` and `tracing-opentelemetry` as Honig does. A span from another version has no context that Honig can use. `cargo tree -d` lists a library that is built in two versions.
