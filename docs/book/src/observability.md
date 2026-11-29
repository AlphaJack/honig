# Observability

The server produces one wide event per request. A wide event is one record with the facts of the request. Send it to your logs from a layer.

## The wide event

The event contains these fields:

- the operation and the route
- the status and the duration
- the body sizes
- the security schemes and the scopes
- the kind of failure, when the request failed
- `panic`: the message of a handler that panicked

The server answers `500` in the error schema to a panic. The response does not contain the message.

The [tutorial](tutorial-server.md#run-it) shows an event as JSON.

Under `into_router` a path that the description does not declare produces an event only with [the server as the fallback](adapters.md#serve-with-axum).

## Send the event to your logs

The server puts the event in the extensions of the response. A layer outside the server gets it from there and sends it anywhere. The server of the tutorial prints one JSON line per request. `TraceLayer::on_response` of tower-http works in the same way:

```rust
{{#include ../../../examples/shop/src/main.rs:log}}
```

## Add your own fields

| Where | Call |
|---|---|
| An operation layer | The `api::RequestEvent` in the extensions of the request, then `event.set(key, value)` |
| A handler | `ctx.event.set(key, value)` |

A key is a `honig::EventKey`. Declare it as a constant. A key with the name of a built-in field then fails to compile:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:event-field}}
```

Add the layer with `operation_layer(tower::util::MapRequestLayer::new(with_tenant))`. A layer outside the server finds no event in the request, because the server creates the event after routing.

## Tracing

With the `tracing` feature each request runs in a span. The span wraps your layers and your handler. It follows the HTTP server conventions of OpenTelemetry: `otel.name`, `http.route` and `http.response.status_code`. Export the spans with `tracing-opentelemetry`.

## Trace context

The `tracing-opentelemetry` feature adds W3C Trace Context:

- Server: the span of a request continues the trace that its `traceparent` header identifies.
- Client: each request carries the `traceparent` and `tracestate` of the current span. A request that already has a `traceparent` keeps it.

Spans join a trace only after a `tracing-opentelemetry` layer exports them:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:trace-context}}
```

Depend on the same versions of `opentelemetry` and `tracing-opentelemetry` as Honig does. A span from another version has no context that Honig can use. `cargo tree -d` lists a library that is built in two versions.
