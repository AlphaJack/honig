# Observability

Get one record of everything that happened to each request, and carry a trace across services.

Each request runs in one `tracing` span. Your layers, your handler and their logs run inside it. The server records the facts of the request on the span as they become known. A `tracing` layer of yours turns the span into one record when it closes: the wide event of the request.

## Read the span of a request

The span is named `request`. It follows the HTTP server conventions of OpenTelemetry where they have a name:

| Field | Value |
|---|---|
| `otel.name` | The method and the path template, such as `GET /products/{productId}` |
| `http.request.method` | The method. A method that is neither standard nor the operation's own is `_OTHER` |
| `http.route` | The path template. Absent for a path that no operation matches |
| `http.response.status_code` | The status |
| `http.request.body.size`, `http.response.body.size` | The body sizes. A streamed body counts as 0 |
| `error.type` | Why the server refused the request, such as `invalid` or `unauthorized` |
| `error.detail` | The body of an `ApiError` as JSON, or what went wrong when the server made the error itself |
| `otel.status_code` | `ERROR` for a `5xx` |
| `operation` | The `operationId` in snake case |
| `schemes`, `scopes` | The security schemes that passed and the scopes that the operation requires, separated by spaces |
| `violations` | How many constraints an `invalid` request broke |

When a handler panics, the server answers `500` in your error schema. The panic message goes to an error event in the span, not to the response.

A path outside the base path of the API reaches your router and not the server, so it gets no span. Make [the server the fallback](adapters.md#serve-with-axum) to give it one.

## Write one record per request

The shop's layer keeps the fields of the span and of every event inside it, and writes them as one JSON line when the span closes. It keeps every failed or slow request and one in `sample` of the others, since only then does it know the status and the duration:

```rust
{{#include ../../../examples/shop/src/telemetry.rs:wide-events}}
```

The shop's server installs it once:

```rust
{{#include ../../../examples/shop/src/cli.rs:telemetry}}
```

The [tutorial](tutorial-server.md#run-it) shows a record.

## Add your own fields

A `tracing` event inside the span adds its fields to the record. Write it in a handler or in an operation layer:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:event-field}}
```

Add the layer with `operation_layer(tower::util::MapRequestLayer::new(record_tenant))`. A layer outside the server runs before the span opens, so its events are not in the record.

## Export metrics

The span of a request has its operation, its status and its duration. So a layer of the same subscriber counts requests with no code in the handlers. The shop's layer adds each closed request span to the histogram `http.server.request.duration` of OpenTelemetry, by operation and status, and writes it in the Prometheus text format:

```rust
{{#include ../../../examples/shop/src/telemetry.rs:metrics}}
```

The shop installs it next to the wide events in `telemetry` above, and its router serves `render()` on `/metrics`, outside both APIs. Count business events, such as orders and refunds, with metrics of your own in the handlers.

The `MetricsLayer` of `tracing-opentelemetry` counts only events whose fields start with `histogram.` or `counter.`, so it can't derive a duration from a span.

## Carry a trace across services

The `tracing-opentelemetry` feature connects your services into one trace with W3C Trace Context:

- **Server.** The span of a request continues the trace that its `traceparent` header identifies.
- **Client.** Each request carries the `traceparent` and `tracestate` of the current span. A request that already has a `traceparent` keeps it.

Spans join a trace only after a `tracing-opentelemetry` layer exports them. The same subscriber writes the records:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/observability.rs:trace-context}}
```

> [!WARNING]
> Depend on the same versions of `opentelemetry` and `tracing-opentelemetry` as Honig does. A span from another version has no context that Honig can use. See [Cargo features](features.md).

Next: [performance](performance.md).
