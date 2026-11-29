# Retries and caching

Honig doesn't retry a request and has no cache. That's on purpose: good libraries for both exist already, and you can plug them in. A `reqwest-middleware` stack adds retries and caching, and `ReqwestMiddlewareTransport` sends through that stack.

One case is built in: a stream of server-sent events reconnects by itself. See [Reconnect a stream of events](client-streams.md#reconnect-a-stream-of-events).

This stack caches with `http-cache-reqwest` and retries with `reqwest-retry`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/adapters.rs:retry}}
```

Each piece of the stack does one job:

| Piece | Job | Watch out |
|---|---|---|
| `RetryTransientMiddleware` | It retries a lost connection, a `5xx`, a `408` or a `429` with exponential backoff. | It ignores `Retry-After`. It also doesn't distinguish methods, so alone it sends a failed `POST` again. |
| `honig::IdempotentOnly` | It lets only the methods that RFC 9110 calls idempotent through to the retry. | Nothing. This is the fix for the row above. |
| `Cache` | It stores responses as RFC 9111 allows and revalidates a stale response with `If-None-Match` or `If-Modified-Since`. A `304` comes back as the cached `200`. | It must build on the same `reqwest` as Honig. That release can be a pre-release. |

> [!WARNING]
> Always wrap the retry in `honig::IdempotentOnly`, as the example does. Without it a failed `POST` is sent again, and an order might be placed twice.

A streamed upload can't be sent twice. Retry middleware doesn't retry it.

## Transports without a middleware stack

`UreqTransport` and the `GlooTransport` of the browser have no middleware stack. They're tower services, so tower layers wrap them. See [Write your own transport](adapters.md#write-your-own-transport).
