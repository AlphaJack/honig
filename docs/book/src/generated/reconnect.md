<!-- Generated from honig/src/client/reconnect.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

Reconnects the stream when it ends or breaks off, as the `EventSource` of a browser does.

The stream keeps a clone of the transport. Wrap a transport that is not `Clone` in an `Arc`.

1. The stream waits for `ItemStream::retry`: the `retry` of the server, or 3 seconds until the server sends
   one.
2. It sends the same request again with `Last-Event-ID`. The server resumes after the last event that arrived
   whole.
3. It discards an event that the connection broke inside. The server sends that event again. So no event is
   lost or received twice.

A failed reconnection is an `Err`, and the next poll tries again. Each wait is twice as long as the one before,
up to a minute. A `429` or `5xx` counts as failed.

The stream ends in these cases:

- The server answers `204` or another status. `declared` decodes that answer as the operation's response: a
  declared error ends the stream with its typed `ClientError::ErrorResponse`, a declared success with no error.
- The response is not `text/event-stream`.
- `ItemStream::max_retries` reconnections failed in a row.
- `ItemStream::no_reconnect` was called. The stream then ends with its body.

Only an event stream reconnects. A stream of another framing ends where its body ends. So does a stream
without a request to send again: a streamed request body cannot be sent twice.

A request whose method is not idempotent, such as `POST`, is sent again only after the server sent an event
`id`: the server then resumes the stream and does not run the operation again (RFC 9110 9.2.2). Without an `id`
the stream ends where its body ends, and a break is an `Err`.
