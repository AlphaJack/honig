<!-- Generated from honig/src/error.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Variant | Meaning |
|---|---|
| `Transport` | The request could not be sent or the connection broke off (connection or TLS for example) |
| `Encode` | A parameter or the body could not be encoded |
| `Decode` | A documented response does not fit its schema; `pointer` says where |
| `UnexpectedMediaType` | The status is declared but the response's `Content-Type` is none that the description declares for it |
| `UnexpectedStatus` | The operation declares the status neither as itself nor as a `default` |
| `ErrorResponse` | A declared response that is no success of the operation: `into_result` returns it as an error |
| `TooLarge` | A body went past this limit in bytes: a response or an item of a stream past the `max_body_bytes` of a client, or a request past the `max_body_bytes` of a server while it arrived |
| `MissingCredentials` | The client has no credentials for any alternative of the `security` of an operation or a WebSocket handshake, so the request is not sent; the text lists the alternatives: schemes joined with `+` when one needs several, or with `or` when one can choose which one to send |
| `Rejected` | A request that a server receives failed while its body arrived or decoded: `?` in a handler answers with the status of the `Rejection` |
| `Reconnected` | A client's WebSocket opened again after this close frame, or after the connection broke off; the server has none of the state of the old connection: send again what set it up, such as a subscription |
