# Send files and streams that never fit in memory

Some bodies don't fit in memory or never end: a photo, an import of the whole stock, a live feed.
In this example we upload a photo of a jar and download it again, send its label as a form, import the stock as JSON Lines and receive the catalog's feed.

## Run it

```console
{{#include generated/run/streams.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/streams.rs}}
```

## Bytes: `Blob` and `Binary`

Bytes have two types. A `Blob` may stream, so your code starts before the last chunk arrives. Honig decodes a field whole, so a field's bytes are in memory as a `Binary`:

| Bytes | Rust type |
|---|---|
| The whole body | `api::Blob`, which may stream, with its media type |
| A field (base64 in JSON) or a multipart part | `api::Binary`, in memory, with a file name and a media type |

Build the `Blob` that fits the body, on either side: `Blob::from(bytes)` for bytes in memory, `stream`, `sized` or `try_stream` for chunks, and `ranged` for a file that a server sends from any offset. [`Blob`](https://docs.rs/honig/latest/honig/struct.Blob.html) says which one fits which body.

A binary response has two client methods: `<op>` waits for every byte, and `<op>_stream` returns before the body arrives, as above. So does a response that may be a sequence or one whole body. `<op>` and each item of a stream stop at the client's `max_body_bytes`, with `ClientError::TooLarge`.

Declare a `Range` header and a `206` response to let a client resume a download. The server answers `Range` requests on a binary `GET` by itself.

## Sequences: `Items`

JSON Lines, JSON text sequences and server-sent events are an `api::Items<T>` when you send them. Build one with `Items::from(vec)` for a list in memory, `stream` for items as they are produced, or `produce` to send them one at a time through a `honig::Sender`. [`Items`](https://docs.rs/honig/latest/honig/struct.Items.html) lists the other ways, also for server-sent events with their fields.

When you receive one, it is a stream that parses each item as it arrives: the program receives the feed with `recv`, and the combinators of `futures-util` work too. An item that doesn't decode, or that breaks the sequence's `minItems`, `maxItems` or `uniqueItems`, is an `Err`. A test that already has the body passes it to `api::ItemStream::new` with its `api::Framing`.

## Server-sent events

A stream of events reconnects by itself and resumes after the last event: the client sends the last `id` back as `Last-Event-ID`. `no_reconnect` turns that off, as the program does. `max_retries(5)` gives up after five failed reconnections in a row. [Request handling](request-handling.md#how-a-stream-of-events-reconnects) describes when the stream waits, retries and ends.

The server decides how a client comes back. `Sse::with_id` gives an event the `id` to resume from, and `Items::retry` says how long to wait. Answer `204` to a client that must stop reconnecting, or a status that you declare, such as the feed's `409`, when you can no longer resume after its `id`: the stream ends with `ClientError::ErrorResponse`. Between events the server sends a keep-alive comment, so a proxy keeps a quiet connection open.

## On the server

These are the shop's handlers that the program called. A binary request body reaches the handler as a stream of its chunks, an `honig::ByteStream`, so the server never buffers a whole upload. This one wants the photo in memory, so it calls `buffered`. A chunk past `max_body_bytes` is an `Err`, and `?` answers `413`. It checks `If-Match` before the first byte arrives and again under the lock:

```rust
{{#include ../../../examples/shop/src/internal.rs:upload}}
```

`image/*` is a media range with no single type to send, so the shop keeps the blob with its upload's media type:

```rust
{{#include ../../../examples/shop/src/internal.rs:download}}
```

A form arrives decoded: the server decodes every part before the handler runs. The whole form counts against `max_body_bytes`, so declare a binary body for a large file. When the description lists several media types for a part, the `part_types` field of the client's `Params` chooses one, such as an `api::PartTypes` that chooses `image/jpeg` for the part `icon`.

```rust
{{#include ../../../examples/shop/src/internal.rs:receive-form}}
```

A JSON Lines body arrives one line at a time:

```rust
{{#include ../../../examples/shop/src/internal.rs:receive-items}}
```

The feed keeps a `tokio::sync::broadcast` channel. The handlers that create and delete products send to it. The loop runs inside [`Items::produce`](https://docs.rs/honig/latest/honig/struct.Items.html#method.produce):

```rust
{{#include ../../../examples/shop/src/internal.rs:live-feed}}
```

Next: [give your API one error format](server-errors.md).
