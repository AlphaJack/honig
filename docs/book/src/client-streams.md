# Streams

Some responses never fit in memory or never end. The client can decode them one item at a time.

## Decode items as they arrive

A response declared as a sequence gets a second method, `<op>_stream`. A sequence is one of these:

- JSON Lines
- JSON text sequences
- server-sent events

`<op>_stream` returns a `Stream` that yields each item as it arrives. Consume it with `futures_util::StreamExt::next`.

The catalog sends each change as a server-sent event:

```yaml
{{#include ../../../examples/shop/openapi.yaml:stream}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:stream}}
```

The plain method without `_stream` waits for the whole body before it decodes. On a feed that never ends it waits for ever.

## Errors inside a stream

An item that does not decode is an `Err`. The items after it can still arrive.

The `minItems`, `maxItems` and `uniqueItems` of the sequence apply as the items arrive:

| Event | Result |
|---|---|
| An item past `maxItems` | `Err` |
| An item that already arrived, with `uniqueItems` | `Err` |
| The stream ends before `minItems` | `Err` |

## Binary responses

A binary response returns the `Response` before its body arrives. `resp.into_body().into_stream()` yields the raw chunks.

## Reconnect a stream of events

A stream of server-sent events reconnects when the connection ends. This function follows the feed of the catalog and stops after five failed reconnections in a row:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:reconnect}}
```

### `ItemStream::reconnecting`

{{#include generated/reconnect.md}}
