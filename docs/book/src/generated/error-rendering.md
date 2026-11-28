<!-- Generated from honig/src/reject.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

Returns the response for a refused request. Its body is the first of these that applies:

1. The body that your handler or a layer set with `ApiError::with_body`.
2. The error body of the description, when the server can fill it by the names of its properties
   (`Rejection::schema`).
3. RFC 9457 `problem+json`.

It is the default `error_response` of an `Api` whose error bodies the server can all fill.
