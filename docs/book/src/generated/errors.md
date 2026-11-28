<!-- Generated from honig/src/error.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Variant | Meaning |
|---|---|
| `Transport` | The request could not be sent or the connection broke off (connection or TLS for example). |
| `Encode` | A parameter or the body could not be encoded. |
| `Decode` | A documented response does not fit its schema. `pointer` says where. |
| `UnexpectedMedia` | The status is declared but the response's `Content-Type` is none that the description declares for it. |
| `NotModified` | `304 Not Modified` to a request that sent `If-None-Match` or `If-Modified-Since`. The operation declares no `304`. The representation that the client has is still current. |
| `UnexpectedStatus` | A status that the operation declares neither as itself nor as a `default`. |
| `TooLarge` | The body of a request went past the `max_body_bytes` of a server while it arrived. Only code on the server side gets this error: a handler that streams the body, or a layer. |
| `MissingCredentials` | The client has no credentials for any alternative of the operation's `security`, so the request is not sent. The text lists the alternatives: schemes joined with `+` when one needs several, or with `or` when one can choose which one to send. |
