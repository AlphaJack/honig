# Retries and caching

Honig does not retry a request and has no cache. A `reqwest-middleware` stack adds both, and `ReqwestMiddlewareTransport` sends through that stack.

One case is built in: a stream of server-sent events reconnects by itself. See [Reconnect a stream of events](client-streams.md#reconnect-a-stream-of-events).

This stack caches with `http-cache-reqwest` and retries with `reqwest-retry`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:retry}}
```

Each piece of the stack does one job:

| Piece | Job | Limits |
|---|---|---|
| `RetryTransientMiddleware` | It retries a lost connection, a `5xx`, a `408` or a `429` with exponential backoff, as `reqwest-retry` 0.9 does. | It ignores `Retry-After`. The backoff alone sets the wait. It does not distinguish methods, so alone it sends a failed `POST` again. |
| `IdempotentOnly` | It lets only the methods that RFC 9110 calls idempotent through to the retry. | None. |
| `Cache` | It stores responses as RFC 9111 allows and revalidates a stale response with `If-None-Match` or `If-Modified-Since`. A `304` comes back as the cached `200`. | Only an alpha builds on `reqwest` 0.13: `http-cache-reqwest` =1.0.0-alpha.11. |

A streamed upload cannot be sent twice. Retry middleware does not retry it.

## Transports without a middleware stack

`UreqTransport` and the `GlooTransport` of the browser have no middleware stack. They are tower services, so tower layers wrap them. See [Write your own transport](adapters.md#write-your-own-transport).
