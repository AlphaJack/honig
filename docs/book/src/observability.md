# Record each request and trace it across services

Each request runs in one `tracing` span. Your layers, your handler and their logs run inside it. The server records the request's facts on the span as they become known. A `tracing` layer of yours turns the span into one record when it closes: the request's wide event.

## Run it

In this example we serve the shop and call it from the client of another service, inside a span named `checkout`. The program prints the record of each request, the spans that OpenTelemetry exports and the count of requests by operation and status:

```console
{{#include generated/run/observability.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/observability.rs}}
```

`serve` comes from the shop's [`demo`](server.md#the-program) module.

## Read the span of a request

The span is named `request`. It follows the HTTP server conventions of OpenTelemetry where they have a name:

| Field | Value |
|---|---|
| `otel.name` | The method and the path template, such as `GET /products/{productId}` |
| `otel.kind` | `server` |
| `http.request.method` | The method; a method that is neither standard nor the operation's own is `_OTHER` |
| `http.route` | The path template; absent for a path that no operation matches |
| `http.response.status_code` | The status |
| `http.request.body.size`, `http.response.body.size` | The body sizes; a streamed body counts as 0 |
| `error.type` | Why the server rejected the request, such as `invalid` or `unauthorized` |
| `error.detail` | The body of an `ApiError` as JSON, or what went wrong when the server made the error itself |
| `otel.status_code` | `ERROR` for a `5xx` |
| `operation` | The `operationId` in snake case |
| `schemes`, `scopes` | The security schemes that passed and the scopes that the operation requires, separated by spaces |
| `violations` | How many constraints an `invalid` request broke |

When a handler panics, the server answers `500` in your error schema. The panic message goes to an error event in the span, not to the response.

A path outside the API's base path reaches your router and not the server, so it gets no span. Make [the server the fallback](adapters.md#serve-with-axum) to give it one.

## Write one record per request

A `tracing` layer keeps the fields of the span and every event inside it, and writes them as one JSON line when the span closes. Only then does it know the status and the duration, so it can keep every failed or slow request and a sample of the others. The shop's [`WideEvents`](https://github.com/AlphaJack/honig/blob/main/examples/shop/src/telemetry.rs) is such a layer.

## Add your own fields

A `tracing` event inside the span adds its fields to the record, such as the `tenant` in the output. Write it in a handler or in an operation layer, such as `record_tenant` in the program. A layer outside the server runs before the span opens, so its events are not in the record.

## Export metrics

A layer in the same subscriber counts requests by the span's operation, status and duration, with no code in the handlers. The shop's [`Metrics`](https://github.com/AlphaJack/honig/blob/main/examples/shop/src/telemetry.rs) layer adds each closed request span to OpenTelemetry's `http.server.request.duration` histogram, by operation and status. Its `render()` writes the histogram in the Prometheus text format, for a route such as `/metrics` outside the API. `shop serve --metrics-addr` serves that route on a listener of its own, for a scraper inside your network: the listener of the APIs does not show it.

## Carry a trace across services

The `tracing-opentelemetry` feature connects your services into one trace with W3C Trace Context:

- **Server.** A request span continues the trace that its `traceparent` header identifies. Each response names that trace in `server-timing: trace;desc=00-<trace id>-<span id>-<flags>`, the form of the W3C Trace Context Level 2 editor's draft, so a client can quote it in a report.
- **Client.** Each request carries the current span's `traceparent` and `tracestate`. A request that already has a `traceparent` keeps it.

Spans join a trace only after a `tracing-opentelemetry` layer exports them. In the output, both request spans are in the `checkout` trace, although the server runs in its own task.

> [!WARNING]
> Depend on the same versions of `opentelemetry` and `tracing-opentelemetry` as Honig does. A span from another version has no context that Honig can use.

Next: [sign in with a session cookie](login.md).
