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
  `?` answers `413` through `error_response`.
- `read_body` in a layer buffers up to the same limit. A layer that verifies a signature over the body and the
  operation that decodes it agree on one number.

A layer outside can only lower the limit. It rejects a request early when its `Content-Length` is too large. Its
answer then has its own body. Map that answer to the error schema with `Server::errors`.

A body without `Content-Length` that such a layer cuts off fails while the server receives it. The server sees
a broken body and answers `400`, not `413`.

### `max_body_bytes_for`

Sets the largest request body in bytes of `operation`, in place of `Server::max_body_bytes`.

An upload takes megabytes where the rest of the API takes kilobytes. A small limit on each small body bounds
what the server buffers while it receives many at once: a body past it gets `413` and is never buffered past it.

### `errors`

Returns the error responses of the description for a layer outside the server, such as a timeout, a body limit
or an IP flood guard. Such a layer then answers in the same error schema as the operations.
