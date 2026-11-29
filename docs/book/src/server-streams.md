# Files and streams

Photos, exports, live feeds: not every body is a small JSON object. Honig has two types for the big ones. Binary bodies use `api::Blob`. Sequences of items use `api::Items<T>`. Both can stream, so a large body never has to fit in memory.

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
{{#include ../../../examples/shop/openapi.yaml:photo-get}}
```

```rust
{{#include ../../../examples/shop/src/lib.rs:download}}
```

Notice `image/*` in the description. A media range has no single type to send, so the blob says which type it is: set it with `Blob::with_media`. The response goes out with that type when it fits the range and with `application/octet-stream` otherwise. A client gets the type back with `Blob::media`.

## Receive an upload

A binary request body reaches your handler as it arrives. A `Blob` is a `Stream` of its chunks, so the server never buffers a whole upload. A handler that writes a file writes each chunk as it comes.

Our handler wants the photo in memory, so it calls `buffered`. A chunk past `max_body_bytes` is an `Err`, and `?` answers `413`:

```yaml
{{#include ../../../examples/shop/openapi.yaml:photo-put}}
```

```rust
{{#include ../../../examples/shop/src/lib.rs:upload}}
```

The handler also calls `ctx.preconditions`, so a client can't overwrite a photo that changed since it last looked. [Conditional requests](server.md#conditional-requests) explains that call.

## Receive a form with a file

A `multipart/form-data` body is a struct with one field per part. The server decodes every part before your handler runs. A file part is an `api::Binary`: its bytes in memory. The catalog has no form, so this example is another API. It stores an icon with a name, such as the logo on a label:

```yaml
requestBody:
  required: true
  content:
    multipart/form-data:
      schema:
        type: object
        required:
          - icon
        properties:
          name:
            type: string
          icon: {}
      encoding:
        icon:
          contentType: image/png, image/jpeg
```

```rust
{{#include ../../../tests/e2e/tests/v32_multipart.rs:receive-form}}
```

A client builds the same struct:

```rust
{{#include ../../../tests/e2e/tests/v32_multipart.rs:send-form}}
```

Multipart bodies need the `multipart` feature of Honig.

> [!TIP]
> The whole form counts against `max_body_bytes`. For a large file declare a binary body, as in [Receive an upload](#receive-an-upload). It reaches the handler as a stream.

## Send a sequence of items

JSON Lines, JSON text sequences and server-sent events use `api::Items<T>`:

| Items | Constructor |
|---|---|
| A list in memory | `Items::List(vec)` |
| Items as they are produced | `Items::stream` with any `Stream` of items |
| Server-sent events with their fields | `Items::events` |

[A live feed](#a-live-feed) below returns `Items::stream` from a channel.

## Receive a sequence of items

A sequential request body is a `Stream` of its items. The server parses each item into its type as it arrives. The `minItems`, `maxItems` and `uniqueItems` of the sequence apply as the items arrive, with the same results as [in the client](client-streams.md#errors-inside-a-stream).

The catalog has no such body, so this example is another API. It accepts the readings of beehives as JSON Lines:

```rust
{{#include ../../../tests/e2e/tests/v32_sse_items.rs:receive-items}}
```

## Send server-sent events

Server-sent events are items with a few extra fields. The records of `Items::events` contain the `id` and the event type of each event. They can also contain a `retry` and comments.

The `id` is what makes reconnecting work: a client that reconnects sends the last `id` back as `Last-Event-ID`, and you resume after it:

```yaml
{{#include ../../../examples/shop/openapi.yaml:stream}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:feed}}
```

Answer `204` to a client that must stop reconnecting.

### A live feed

A running server sends each change when it happens. Here's a pattern that works well: keep a `tokio::sync::broadcast` channel in your `Api`. The handlers that change the catalog send to it. The handler of the feed subscribes and returns the stream as `Items::stream`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:live-feed}}
```

## Range requests

A download that resumes and a video player that seeks both ask for a part of a file. You don't have to handle that.

{{#include generated/ranges.md}}
