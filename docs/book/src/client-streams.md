# Streams

Some responses never fit in memory or never end. The client can decode them one item at a time.

## Decode items as they arrive

The method of an operation whose response is a sequence returns a `Stream`. A sequence is one of these:

- JSON Lines
- JSON text sequences
- server-sent events

The stream yields each item as it arrives. Consume it with `futures_util::StreamExt::next`.

The catalog sends each change as a server-sent event:

```yaml
{{#include ../../../examples/shop/openapi.yaml:stream}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:stream}}
```

Some operations offer the same response as a sequence or as one whole body, such as JSON Lines or a JSON array. They have two methods. `<op>` waits for the whole body and decodes it. `<op>_stream` yields each item as it arrives.

## Errors inside a stream

An item that does not decode is an `Err`. The items after it can still arrive.

The `minItems`, `maxItems` and `uniqueItems` of the sequence apply as the items arrive:

| Event | Result |
|---|---|
| An item past `maxItems` | `Err` |
| An item that already arrived, with `uniqueItems` | `Err` |
| The stream ends before `minItems` | `Err` |

## Binary bodies

A binary body is an `api::Blob`, in a response and in a request.

An operation with a binary response has two methods. Both return the `Response` of the operation, with the `Blob` as the `body` of its variant:

| You want | Call |
|---|---|
| Every byte in memory | `<op>`, then `body.collect().await` |
| Each chunk as it arrives | `<op>_stream`. It returns before the body arrives. Then `body.next().await`, because a `Blob` is a `Stream` of its chunks. |
| The media type that the server sent | `body.media()` |

To send one, build the `Blob` that fits the upload:

| Upload | Constructor |
|---|---|
| Bytes in memory | `Blob::from(bytes)` |
| Chunks that your code produces, such as a file that it reads | `Blob::stream` with any `Stream` of chunks. The request goes out chunked. |
| Chunks of a known total length | `Blob::sized`. The request goes out with `Content-Length`, for a server that accepts no chunked body. |
| Chunks that can fail partway | `Blob::try_stream`. An error ends the body as failed, so the receiver never accepts a short body as a whole one. |

A streamed upload cannot be sent twice, so [a retry](client-retries.md) does not repeat it.

## Reconnect a stream of events

A stream of server-sent events reconnects when the connection ends. This function follows the feed of the catalog and stops after five failed reconnections in a row:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:reconnect}}
```

### How a stream reconnects

The stream behaves as the `EventSource` of a browser does. `ItemStream` is its type.

{{#include generated/reconnect.md:5:}}
