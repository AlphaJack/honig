<!-- Generated from honig/src/server/range.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

Range requests (RFC 9110 section 14): one byte range of a binary response, for a download that resumes or a
player that seeks.

The examples are for a body of 5000 bytes. Its last byte has the position 4999.

The server answers `Range` itself on a `GET` whose success response is binary, such as `application/zip` or an
image. Your handler returns the whole body as usual:

| Request | Response |
|---|---|
| No `Range` | `200` with `Accept-Ranges: bytes` |
| `Range: bytes=1000-`, from byte 1000 to the end | `206 Partial Content` with `Content-Range: bytes 1000-4999/5000` |
| `Range: bytes=0-499`, the first 500 bytes | `206` with `Content-Range: bytes 0-499/5000` |
| `Range: bytes=-500`, the last 500 bytes | `206` with `Content-Range: bytes 4500-4999/5000` |
| A range that starts past the end | `416 Range Not Satisfiable` with `Content-Range: bytes */5000` |
| `If-Range` next to it with an `ETag` or date that the body no longer has | `200`: the whole new body |

Only a body of known length can be cut:

- A body in memory. The shared bytes of a `Blob` are cut without a copy.
- A `Blob::ranged`. The server calls its `open(first, last)` once with the bytes that it
  sends. So the bytes before the range are never loaded.

These go out whole with no `Accept-Ranges`, as RFC 9110 allows:

- A `Blob::stream` of unknown length.
- JSON and other structured bodies.
- A request for several ranges.
- A `Range` that does not parse.

An operation that declares a `206`, a `2XX` or a `Range` parameter of its own answers ranges in its handler. The
server leaves such an operation alone.
