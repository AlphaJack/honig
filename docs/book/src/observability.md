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

## Run it

This program serves the shop and calls it from the client of another service, inside a span named `checkout`. It prints the record of each request, the spans that OpenTelemetry exports and the count of requests by operation and status:

```console
$ cargo run --package shop --example observability
record:   {"http.request.body.size":36,"http.request.method":"POST","http.response.body.size":43,"http.response.status_code":201,"http.route":"/products","operation":"create_product","otel.kind":"server","otel.name":"POST /products","schemes":"bearer","scopes":"staff","tenant":"acme"}
span:     POST /products in trace 1
record:   {"http.request.body.size":0,"http.request.method":"GET","http.response.body.size":29,"http.response.status_code":404,"http.route":"/products/{productId}","operation":"get_product","otel.kind":"server","otel.name":"GET /products/{productId}","schemes":"bearer","tenant":"acme"}
span:     GET /products/{productId} in trace 1
span:     checkout in trace 1
metric:   http_server_request_duration_seconds_count{operation="create_product",http_response_status_code="201"} 1
metric:   http_server_request_duration_seconds_count{operation="get_product",http_response_status_code="404"} 1
```

## Write one record per request

A `tracing` layer keeps the fields of the span and of every event inside it, and writes them as one JSON line when the span closes. Only then does it know the status and the duration, so it can keep every failed or slow request and a sample of the others. The shop's [`WideEvents`](https://github.com/AlphaJack/honig/blob/main/examples/shop/src/telemetry.rs) is such a layer.

## Add your own fields

A `tracing` event inside the span adds its fields to the record, such as the `tenant` above. Write it in a handler or in an operation layer, such as `record_tenant` below. A layer outside the server runs before the span opens, so its events are not in the record.

## Export metrics

The span of a request has its operation, its status and its duration. So a layer of the same subscriber counts requests with no code in the handlers. The shop's [`Metrics`](https://github.com/AlphaJack/honig/blob/main/examples/shop/src/telemetry.rs) layer adds each closed request span to the histogram `http.server.request.duration` of OpenTelemetry, by operation and status. Its `render()` writes the histogram in the Prometheus text format, for a route such as `/metrics` outside the API. Count business events, such as orders and refunds, with metrics of your own in the handlers.

The `MetricsLayer` of `tracing-opentelemetry` counts only events whose fields start with `histogram.` or `counter.`, so it can't derive a duration from a span.

## Carry a trace across services

The `tracing-opentelemetry` feature connects your services into one trace with W3C Trace Context:

- **Server.** The span of a request continues the trace that its `traceparent` header identifies.
- **Client.** Each request carries the `traceparent` and `tracestate` of the current span. A request that already has a `traceparent` keeps it.

Spans join a trace only after a `tracing-opentelemetry` layer exports them. Above, the spans of both requests are in the trace of `checkout`, although the server runs in a task of its own.

> [!WARNING]
> Depend on the same versions of `opentelemetry` and `tracing-opentelemetry` as Honig does. A span from another version has no context that Honig can use. See [Cargo features](features.md).

## The program

```rust
{{#include ../../../examples/shop/examples/observability.rs}}
```

Next: [sign in with a session cookie](recipe-login.md).
