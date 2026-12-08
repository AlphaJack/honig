# Files and streams

Some bodies don't fit in memory or never end: a photo, an import of the whole stock, a live feed. In this example we upload a photo of a jar and download it again, send its label as a form, import the stock as JSON Lines and read the feed of the catalog. The shop runs in memory, so the client sends each request straight to its server.

## Run it

```console
$ cargo run --package shop --example streams
uploaded:   the photo of product 0
downloaded: 26 bytes of image/png
labelled:   ACA-0042
imported:   2 lines
feed:       created Acacia honey
```

## The program

```rust
{{#include ../../../examples/shop/examples/streams.rs}}
```

## Bytes: `Blob` and `Binary`

Bytes have two types. A field can't stream, so only a whole body is a `Blob`:

| The bytes are | Type |
|---|---|
| The whole body | `api::Blob`, which may stream, with its media type |
| A field (base64 in JSON) or a multipart part | `api::Binary`, in memory, with a file name and a media type |

Build the `Blob` that fits the body, on either side:

| Body | Constructor |
|---|---|
| Bytes in memory | `Blob::from(bytes)` |
| Chunks that your code produces, such as a file | `Blob::stream` with any `Stream` of chunks. It goes out chunked. |
| Chunks of a known total length | `Blob::sized`. It goes out with `Content-Length`. |
| Chunks that can fail partway | `Blob::try_stream`. An error breaks the body off, so the receiver never accepts a short body as a whole one. |
| A file that can open at an offset (server) | `Blob::ranged`. The server opens it where a requested range starts. |

A binary response has two client methods. `<op>` waits for every byte: call `body.collect().await`. `<op>_stream` returns before the body arrives, as above. `body.media()` is the media type that the server sent. A streamed upload can't be sent twice, so a retry doesn't repeat it.

A description that declares a `Range` header and a `206` response lets a client resume a download: the `206` variant carries the `Content-Range`. The server answers `Range` requests on a binary `GET` by itself.

## Sequences: `Items`

JSON Lines, JSON text sequences and server-sent events are an `api::Items<T>` when you send them:

| Items | Constructor |
|---|---|
| A list in memory | `Items::from(vec)` |
| Items as they are produced | `Items::stream` with any `Stream` of items |
| Items that your code sends one at a time | `Items::produce`: your producer gets an `honig::ItemSink`, and `send(item).await` sends one |
| Server-sent events with their fields | `Items::from_events` with a list, `Items::events` with a `Stream`, or `Items::produce_events` to send them one at a time |

When you receive one, it is a stream: read it with `recv`, or with the combinators of `futures-util`. Each item is parsed as it arrives. An item that doesn't decode, or that breaks the `minItems`, `maxItems` or `uniqueItems` of the sequence, is an `Err`. To decode a body that you already have, such as one in a test, pass it to `api::ItemStream::new` with its `honig::Framing`.

Some operations offer the same response as a sequence or as one whole body. They have two methods: `<op>` decodes the whole body, and `<op>_stream` yields each item as it arrives.

## Server-sent events

A stream of events reconnects by itself and resumes after the last event: the client sends the last `id` back as `Last-Event-ID`. `no_reconnect` turns that off, as the program does. `max_retries(5)` gives up after five failed reconnections in a row. [Request handling](request-handling.md#how-a-stream-of-events-reconnects) describes when the stream waits, retries and ends.

On the server, `Sse::with_id` gives an event its `id`, and `Items::retry` tells clients how long to wait before they reconnect. Answer `204` to a client that must stop reconnecting. Answer a status that you declare, such as `409`, when you can no longer resume after its `id`: the client gets it as the typed `Error` of the operation.

An event stream sends an empty comment after 15 quiet seconds. Many proxies close a connection that is idle for 60 seconds. The comment keeps it open, and a failed write tells the server that the client left.

## The server side

These are the handlers of the shop that the program called. A binary request body reaches the handler as a stream of its chunks, an `honig::ByteStream`, so the server never buffers a whole upload. This one wants the photo in memory, so it calls `buffered`. A chunk past `max_body_bytes` is an `Err`, and `?` answers `413`. It checks `If-Match` before the first byte arrives and again under the lock:

```rust
{{#include ../../../examples/shop/src/internal.rs:upload}}
```

`image/*` is a media range with no single type to send, so the shop keeps the blob with the media type of its upload:

```rust
{{#include ../../../examples/shop/src/internal.rs:download}}
```

A form arrives decoded: the server decodes every part before the handler runs. The whole form counts against `max_body_bytes`, so declare a binary body for a large file. Multipart bodies need the `base64` feature of Honig. When the description lists several media types for a part, the `part_types` field of the client's `Params` chooses one, such as `honig::PartTypes::from([("icon", "image/jpeg")])`.

```rust
{{#include ../../../examples/shop/src/internal.rs:receive-form}}
```

A JSON Lines body arrives one line at a time:

```rust
{{#include ../../../examples/shop/src/internal.rs:receive-items}}
```

The feed keeps a `tokio::sync::broadcast` channel. The handlers that create and delete products send to it. When the client leaves, the body is dropped and the loop with it:

```rust
{{#include ../../../examples/shop/src/internal.rs:live-feed}}
```

Next: [errors on the server](server-errors.md).
