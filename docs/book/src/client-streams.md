# Streams

For a response that doesn't fit in memory or never ends, the client yields the items one at a time.

## Decode items as they arrive

When the response of an operation is a sequence, its method returns a `Stream`. A sequence is one of these:

- JSON Lines
- JSON text sequences
- server-sent events

Read the stream one item at a time with `recv`. It is also a `Stream` for the combinators of `futures-util`.

The catalog sends each change as a server-sent event:

```yaml
{{#include ../../../examples/shop/openapi.yaml:stream}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:stream}}
```

Some operations offer the same response as a sequence or as one whole body, such as JSON Lines or a JSON array. They have two methods: `<op>` waits for the whole body and decodes it, and `<op>_stream` yields each item as it arrives.

## Errors inside a stream

An item that doesn't decode is an `Err`. The items after it still arrive.

The `minItems`, `maxItems` and `uniqueItems` of the sequence apply as the items arrive:

| Event | Result |
|---|---|
| An item past `maxItems` | `Err` |
| An item that already arrived, with `uniqueItems` | `Err` |
| The stream ends before `minItems` | `Err` |

## Binary bodies

A binary body is an `api::Blob`, in a response and in a request.

### Download

An operation with a binary response has two methods. Both return the `Response` of the operation, with the `Blob` as the `body` of its variant:

| You want | Call |
|---|---|
| Every byte in memory | `<op>`, then `body.collect().await` |
| Each chunk as it arrives | `<op>_stream`. It returns before the body arrives. Then `body.next().await`, because a `Blob` is a `Stream` of its chunks. |
| The media type that the server sent | `body.media()` |

### Upload

Build the `Blob` that fits your upload:

| Upload | Constructor |
|---|---|
| Bytes in memory | `Blob::from(bytes)` |
| Chunks that your code produces, such as a file | `Blob::stream` with any `Stream` of chunks. The request goes out chunked. |
| Chunks of a known total length | `Blob::sized`. The request goes out with `Content-Length`, for a server that accepts no chunked body. |
| Chunks that can fail partway | `Blob::try_stream`. An error ends the body as failed, so the receiver never accepts a short body as a whole one. |

A streamed upload can't be sent twice, so [a retry](client-retries.md) doesn't repeat it.

## Reconnect a stream of events

A stream of server-sent events reconnects by itself and resumes after the last event. This function follows the feed of the catalog and gives up after five failed reconnections in a row:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:reconnect}}
```

[Request handling](request-handling.md#how-a-stream-of-events-reconnects) describes when the stream waits, retries and ends.
