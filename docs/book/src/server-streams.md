# Files and streams

Send or receive a body too large for memory, such as a file or an endless feed.

Binary bodies use `api::Blob`. Sequences of items use `api::Items<T>`. Both can stream, so a large body never has to fit in memory.

## Send a binary response

Build the `Blob` that fits your body:

| Body | Constructor |
|---|---|
| Bytes in memory | `Blob::from(bytes)` |
| A large download | `Blob::stream` with any `Stream` of chunks |
| A download that can fail partway, such as a file that is read while it is sent | `Blob::try_stream`. An error breaks the response off, so the client never accepts a short body as a whole one. |
| A file that can open at an offset | `Blob::ranged`. The server opens it where a requested range starts. |

The catalog serves the photo of a product in the format of its upload:

```yaml
{{#include ../../../examples/shop/internal.yaml:photo-get}}
```

```rust
{{#include ../../../examples/shop/src/internal.rs:download}}
```

`image/*` is a media range with no single type to send, so the blob states its type with [`Blob::with_media`](https://docs.rs/honig/latest/honig/struct.Blob.html#method.with_media).

## Receive an upload

A binary request body reaches your handler as a `Stream` of its chunks, an `honig::ByteStream`, so the server never buffers a whole upload. This handler wants the photo in memory, so it calls `buffered`. A chunk past `max_body_bytes` is an `Err`, and `?` answers `413`:

```yaml
{{#include ../../../examples/shop/internal.yaml:photo-put}}
```

```rust
{{#include ../../../examples/shop/src/internal.rs:upload}}
```

The handler checks `If-Match` twice. The first check runs before a byte of the photo arrives, so a client with a stale version uploads nothing. The second runs under the lock, because another upload may have stored a version meanwhile. [Conditional requests](server.md#answer-a-conditional-request) explains `ctx.preconditions`.

## Receive a form with a file

A `multipart/form-data` body is a struct with one field per part. The server decodes every part before your handler runs. A file part is an `api::Binary`: its bytes in memory. The internal API of the honey shop stores the label of a jar: an image with a title.

```yaml
{{#include ../../../examples/shop/internal.yaml:label}}
```

```rust
{{#include ../../../examples/shop/src/internal.rs:receive-form}}
```

[Send a form with a file](client-streams.md#send-a-form-with-a-file) shows the client side.

Multipart bodies need the `base64` feature of Honig.

> [!TIP]
> The whole form counts against `max_body_bytes`. For a large file declare a binary body, as in [Receive an upload](#receive-an-upload). It reaches the handler as a stream.

## Send a sequence of items

JSON Lines, JSON text sequences and server-sent events use `api::Items<T>`:

| Items | Constructor |
|---|---|
| A list in memory | `Items::from(vec)` |
| Items as they are produced | `Items::stream` with any `Stream` of items |
| Items that your code sends one at a time | `Items::produce`: your producer gets an `honig::ItemSink`, and `send(item).await` sends one |
| Server-sent events with their fields | `Items::from_events` with a list, `Items::events` with a `Stream`, or `Items::produce_events` to send them one at a time |

## Receive a sequence of items

A sequential request body is a `Stream` of its items. The server parses each item into its type as it arrives. The `minItems`, `maxItems` and `uniqueItems` of the sequence apply as the items arrive, with the same results as [in the client](client-streams.md#handle-an-error-inside-a-stream).

The internal API of the honey shop imports its stock as JSON Lines:

```yaml
{{#include ../../../examples/shop/internal.yaml:import}}
```

```rust
{{#include ../../../examples/shop/src/internal.rs:receive-items}}
```

[Send a sequence of items](client-streams.md#send-a-sequence-of-items) shows the client side.

## Send server-sent events

The records of `Items::from_events` and `Items::events` contain the `id` and the event type of each event, and optionally a `retry` and comments. A client that reconnects sends the last `id` back as `Last-Event-ID`, and you resume after it:

```yaml
{{#include ../../../examples/shop/internal.yaml:stream}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:feed}}
```

Answer `204` to a client that must stop reconnecting. Answer a status that you declare, such as `409`, when you can no longer resume after its `id`: the client gets it as the typed `Error` of the operation.

An event stream sends an empty comment after 15 quiet seconds. Many proxies and load balancers close a connection that is idle for 60 seconds. The comment keeps it open, and a failed write tells the server that the client left. [`Items::heartbeat`](https://docs.rs/honig/latest/honig/enum.Items.html#method.heartbeat) explains how to change it.

### A live feed

To send each change when it happens, keep a `tokio::sync::broadcast` channel in your `Api`. The handlers that create and delete products send to it. The shop's feed subscribes and sends each change with `Items::produce`. When the client leaves, the body is dropped and the loop with it:

```rust
{{#include ../../../examples/shop/src/internal.rs:live-feed}}
```

## Answer a range request

The server answers `Range` requests on a binary `GET` by itself. See [Request handling](request-handling.md#range-requests).

Next: [errors on the server](server-errors.md).
