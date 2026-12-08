# Send files and streams that never fit in memory

Some bodies don't fit in memory or never end: a photo, an import of the whole stock, a live feed. In this example we upload a photo of a jar and download it again, send its label as a form, import the stock as JSON Lines and read the catalog's feed.

## Run it

```console
{{#include generated/run/streams.console}}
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

Build the `Blob` that fits the body, on either side: `Blob::from(bytes)` for bytes in memory, `stream`, `sized` or `try_stream` for chunks, and `ranged` for a file that a server sends from any offset. [`Blob`](https://docs.rs/honig/latest/honig/struct.Blob.html) says which one fits which body.

A binary response has two client methods. `<op>` waits for every byte: call `body.collect().await`. `<op>_stream` returns before the body arrives, as above. `body.media()` is the media type that the server sent. A streamed upload can't be sent twice, so a retry doesn't repeat it.

A description that declares a `Range` header and a `206` response lets a client resume a download: the `206` variant carries the `Content-Range`. The server answers `Range` requests on a binary `GET` by itself.

## Sequences: `Items`

JSON Lines, JSON text sequences and server-sent events are an `api::Items<T>` when you send them: `Items::from(vec)` for a list in memory, `stream` for items as they are produced, `produce` to send one at a time through an `honig::ItemSink`, and `from_events`, `events` or `produce_events` for server-sent events with their fields. [`Items`](https://docs.rs/honig/latest/honig/struct.Items.html) has the details.

When you receive one, it is a stream: read it with `recv`, or with the combinators of `futures-util`. Each item is parsed as it arrives. An item that doesn't decode, or that breaks the sequence's `minItems`, `maxItems` or `uniqueItems`, is an `Err`. To decode a body that you already have, such as one in a test, pass it to `api::ItemStream::new` with its `honig::Framing`.

Some operations offer the same response as a sequence or as one whole body. They have two methods: `<op>` decodes the whole body, and `<op>_stream` yields each item as it arrives.

## Server-sent events

A stream of events reconnects by itself and resumes after the last event: the client sends the last `id` back as `Last-Event-ID`. `no_reconnect` turns that off, as the program does. `max_retries(5)` gives up after five failed reconnections in a row. [Request handling](request-handling.md#how-a-stream-of-events-reconnects) describes when the stream waits, retries and ends.

On the server, `Sse::with_id` gives an event its `id`, and `Items::retry` tells clients how long to wait before they reconnect. Answer `204` to a client that must stop reconnecting. Answer a status that you declare, such as `409`, when you can no longer resume after its `id`: the client gets it as the operation's typed `Error`.

An event stream sends an empty comment after 15 quiet seconds, so a proxy keeps the connection open and a failed write tells the server that the client left.

## The server side

These are the shop's handlers that the program called. A binary request body reaches the handler as a stream of its chunks, an `honig::ByteStream`, so the server never buffers a whole upload. This one wants the photo in memory, so it calls `buffered`. A chunk past `max_body_bytes` is an `Err`, and `?` answers `413`. It checks `If-Match` before the first byte arrives and again under the lock:

```rust
{{#include ../../../examples/shop/src/internal.rs:upload}}
```

`image/*` is a media range with no single type to send, so the shop keeps the blob with its upload's media type:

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
