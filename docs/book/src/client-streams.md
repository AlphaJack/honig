# Streams

For a response that doesn't fit in memory or never ends, the client yields the items one at a time.

## Decode items as they arrive

When the response of an operation is a sequence, its method returns a `Stream`. A sequence is one of these:

- JSON Lines
- JSON text sequences
- server-sent events

Read the stream one item at a time with `recv`. It is also a `Stream` for the combinators of `futures-util`.

To decode a body that you already have, such as one in a test, pass it to `api::ItemStream::new` with its `honig::Framing`, such as `Framing::Sse`.

The catalog sends each change as a server-sent event:

```yaml
{{#include ../../../examples/shop/internal.yaml:stream}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:stream}}
```

Some operations offer the same response as a sequence or as one whole body, such as JSON Lines or a JSON array. They have two methods: `<op>` waits for the whole body and decodes it, and `<op>_stream` yields each item as it arrives.

## Handle an error inside a stream

An item that doesn't decode, or that breaks a limit of the sequence, is an `Err`. [`ItemStream`](https://docs.rs/honig/latest/honig/struct.ItemStream.html) lists each case.

## Download or upload a binary body

A binary body is an `api::Blob`, in a response and in a request.

Bytes have two types. A field cannot stream, so only a whole body is a `Blob`:

| The bytes are | Type |
|---|---|
| A field (base64 in JSON) or a multipart part | [`Binary`](https://docs.rs/honig/latest/honig/struct.Binary.html), in memory, with a file name and a media type |
| The whole body | [`Blob`](https://docs.rs/honig/latest/honig/struct.Blob.html), which may stream, with its media type |

### Download

An operation with a binary response has two methods. Both return the `Response` of the operation, with the `Blob` as the `body` of its variant:

| You want | Call |
|---|---|
| Every byte in memory | `<op>`, then `body.collect().await` |
| Each chunk as it arrives | `<op>_stream`. It returns before the body arrives. Then `body.next().await`, because a `Blob` is a `Stream` of its chunks. |
| The media type that the server sent | `body.media()` |

### Resume a download

A description that declares a `Range` header and a `206` response lets a client ask for the bytes it lacks. The lab that certifies the shop's honey does:

```yaml
{{#include ../../../examples/shop/lab.yaml:range}}
```

The `206` variant has the `Content-Range` that says which bytes came:

```rust
{{#include ../../../tests/e2e/tests/internal/lab.rs:resume}}
```

### Upload

Build the `Blob` that fits your upload:

| Upload | Constructor |
|---|---|
| Bytes in memory | `Blob::from(bytes)` |
| Chunks that your code produces, such as a file | `Blob::stream` with any `Stream` of chunks. The request goes out chunked. |
| Chunks of a known total length | `Blob::sized`. The request goes out with `Content-Length`, for a server that accepts no chunked body. |
| Chunks that can fail partway | `Blob::try_stream`. An error ends the body as failed, so the receiver never accepts a short body as a whole one. |

A streamed upload can't be sent twice, so [a retry](client-retries.md) doesn't repeat it.

## Send a form with a file

A `multipart/form-data` request body is a struct with one field per part. A file part is an `api::Binary`: its bytes in memory. The internal API of the honey shop stores the label of a jar, an image with a title:

```rust
{{#include ../../../tests/e2e/tests/internal/main.rs:send-form}}
```

Multipart bodies need the `base64` feature of Honig. When the description lists several media types for a part, the `part_types` field of `Params` chooses one, such as `honig::PartTypes::from([("icon", "image/jpeg")])`. A part that it does not name goes out as the first listed type. [Receive a form with a file](server-streams.md#receive-a-form-with-a-file) shows the server side.

## Send a sequence of items

A JSON Lines or JSON text sequence request body is an `api::Items`. The internal API imports its stock as JSON Lines:

```rust
{{#include ../../../tests/e2e/tests/internal/main.rs:send-items}}
```

[Send a sequence of items](server-streams.md#send-a-sequence-of-items) lists the constructors of `Items`. [Receive a sequence of items](server-streams.md#receive-a-sequence-of-items) shows the server side.

## Reconnect a stream of events

A stream of server-sent events reconnects by itself and resumes after the last event. This function follows the feed of the catalog and gives up after five failed reconnections in a row. A `409` that the description declares arrives as the typed `Error` of the operation: here the feed no longer knows the last event, so the caller reads the catalog again:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:reconnect}}
```

[Request handling](request-handling.md#how-a-stream-of-events-reconnects) describes when the stream waits, retries and ends.

Next: [OAuth2 on the client](client-oauth.md).
