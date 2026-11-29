<!-- Generated from honig/src/server/service.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

The server of an API: its operations with the tower layers between routing and each operation.

The generated `api::Server::new(api)` starts one. Layers run in the order in which they are added. The first one is
the outermost, as with the `ServiceBuilder` of tower.

Each layer is a tower `Service` of `http::Request<Body>`. It answers with a `Response` or with an error that
becomes an `ApiError`. That error goes out in the error schema that the description declares. Generic tower
layers such as `Timeout`, `LoadShed` and `ConcurrencyLimit` fit too. Their `BoxError` becomes a `503`.

### `max_body_bytes`

Sets the largest request body in bytes that the server buffers. Larger ones get `413`. Default: 16 MiB.

The limit is a setting of the server and not a layer outside it, such as `RequestBodyLimitLayer` of
tower-http:

- The server buffers the body itself to decode it. It keeps the body in memory. So it needs a limit even with
  no layer around it.
- A streamed `Blob` fails the chunk that goes past the limit. The handler gets that error, and
  `?` answers `413` in the error schema of the description.
- `read_body` in a layer buffers up to the same limit. A layer that verifies a signature over the body and the
  operation that decodes it agree on one number.

A layer outside can only lower the limit. It refuses a request early when its `Content-Length` is too large. Its
answer then has its own body. Map that answer to the error schema with `Server::errors`.

A body without `Content-Length` that such a layer cuts off fails while the server receives it. The server sees
a broken body and answers `400`, not `413`.

### `error_response`

Sets the response for a request that the server answers itself, without the response of your handler.

The causes are: no route, bad input, missing credentials, the `Err` of a layer, a value that does not fit, the
`Err` of a handler and an encoding failure.

Default: the `error_response` of the generated `Api`. This method replaces it for this server alone.

### `errors`

Returns the error responses of the description for a layer outside the server, such as a timeout, a body limit
or an IP flood guard. Such a layer then answers in the same error schema as the operations.
