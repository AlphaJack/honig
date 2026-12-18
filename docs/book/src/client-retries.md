# Retry and cache the requests of a client

Honig doesn't retry a request and has no cache. A `reqwest-middleware` stack adds both, and `ReqwestMiddlewareTransport` sends through that stack. One case is built in: a stream of server-sent events reconnects by itself, as [Server-sent events](streams.md#server-sent-events) shows.

In this example the stack caches with `http-cache-reqwest` and retries with `reqwest-retry`. We serve the shop over HTTP, make it fail when we ask it to and count the requests that reach it.

## Run it

```console
{{#include generated/run/retries.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/retries.rs}}
```

`serve` comes from the shop's [`demo`](server.md#the-program) module.

## The pieces of the stack

| Middleware | Purpose | Caveat |
|---|---|---|
| `RetryTransientMiddleware` | Retries of a lost connection, a `5xx`, a `408` or a `429` with exponential backoff | Ignores `Retry-After`; retries a failed `POST` too, since it doesn't distinguish methods |
| `honig::IdempotentOnly` | Retries limited to the methods that RFC 9110 calls idempotent and to operations whose description declares the `Idempotency-Key` header | An `Idempotency-Key` header that the description doesn't declare doesn't count |
| `Cache` | RFC 9111 caching, with revalidation through `If-None-Match` or `If-Modified-Since`; a `304` comes back as the cached `200` | Shared by default, and a shared cache stores no answer to a request with `Authorization`: set `shared: false`; needs the same `reqwest` as Honig |

> [!WARNING]
> Always wrap the retry in `honig::IdempotentOnly`, as the example does. Without it a failed `POST` is sent again, and an order might be placed twice.

## Retry a `POST`

A server that declares an `Idempotency-Key` header parameter runs a request once per key, so `IdempotentOnly` retries a `POST` of that operation. Set the key as that parameter, a new UUID for each call: a retry sends the same request, key included. Reuse a key across calls only where the server documents what such a key means. A retry that arrives while the first request still runs may get `409 Conflict`.

## Retry with a transport that has no middleware stack

`UreqTransport` and the `GlooTransport` of the browser have no middleware stack. They're tower services, so tower layers wrap them. See [Set timeouts and headers](adapters.md#set-timeouts-and-headers).

Next: [write a handler](server.md).
