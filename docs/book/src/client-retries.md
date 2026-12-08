# Retries and caching

Honig doesn't retry a request and has no cache. A `reqwest-middleware` stack adds both, and `ReqwestMiddlewareTransport` sends through that stack. One case is built in: a stream of server-sent events reconnects by itself, as [Files and streams](streams.md#server-sent-events) shows.

In this example the stack caches with `http-cache-reqwest` and retries with `reqwest-retry`. We serve the shop over HTTP, make it fail when we ask it to and count the requests that reach it.

## Run it

```console
$ cargo run --package shop --example retries
list:     ok after 2 requests
create:   503 after 1 request
again:    Acacia honey has the id 0
first:    Acacia honey, sent no If-None-Match (1 request)
second:   Acacia honey, sent If-None-Match: "0" (1 request)
```

## The program

```rust
{{#include ../../../examples/shop/examples/retries.rs}}
```

## The pieces of the stack

| Piece | Job | Watch out |
|---|---|---|
| `RetryTransientMiddleware` | It retries a lost connection, a `5xx`, a `408` or a `429` with exponential backoff. | It ignores `Retry-After`. It also doesn't distinguish methods, so alone it sends a failed `POST` again. |
| `honig::IdempotentOnly` | It lets only the methods that RFC 9110 calls idempotent through to the retry. | Nothing. This is the fix for the row above. |
| `Cache` | It stores responses as RFC 9111 allows and revalidates a stale response with `If-None-Match` or `If-Modified-Since`. A `304` comes back as the cached `200`. | It is a shared cache by default, and a shared cache stores no answer to a request with `Authorization`: set `shared: false`. It must build on the same `reqwest` as Honig. That release can be a pre-release. |

> [!WARNING]
> Always wrap the retry in `honig::IdempotentOnly`, as the example does. Without it a failed `POST` is sent again, and an order might be placed twice.

## Retry with a transport that has no middleware stack

`UreqTransport` and the `GlooTransport` of the browser have no middleware stack. They're tower services, so tower layers wrap them. See [Set timeouts and headers](adapters.md#set-timeouts-and-headers).

Next: [the server](server.md).
