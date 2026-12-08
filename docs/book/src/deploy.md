# Deploy

Put a proxy that ends TLS in front of the server and pass it plain HTTP. This page lists what the proxy must do for the server. To serve routes of your own beside the API, see [Adapters](adapters.md#serve-with-axum).

## What the proxy sets

- **A body limit above `max_body_bytes`.** Then the server refuses a larger body with `413` in your error schema. A proxy with a lower limit answers with an error page of its own.
- **No buffering of responses.** A buffering proxy delivers every event of a stream at once when it ends.
- **`X-Forwarded-For`.** The address of each connection is the proxy's. A layer of yours trusts the header from your proxy only and inserts a `honig::ClientAddr`, which `honig::peer` returns first ([Layers](layers.md#find-the-client-behind-a-proxy)).

## Client certificates through the proxy

For `mutualTLS` the proxy verifies the certificate against the CA of your clients and reports the result in two headers, such as `X-Client-Verify` and `X-Client-Subject`. The `verify_` method of [Authentication](authentication.md#verify-a-client-certificate) reads them.

The proxy must replace a copy of those headers that the client sent, so a client cannot vouch for itself. Let a client without a certificate connect, so it can call the operations of the other schemes.

## A web app on another site

A web app at `https://app.example.com` that calls the API at `https://api.example.com` signs in with the session cookie. A browser sends that cookie across sites only when both allow it:

- The cookie has `SameSite=None; Secure`. `SameSite=Lax` or `Strict` keeps it to requests from the site of the API.
- The answer allows credentials for the origin of the web app. `CorsLayer::permissive()` answers `*`, which a browser does not accept with credentials, so list the origins, as [the program](#the-program) below does.

## Large uploads

A client that sends `Expect: 100-continue` waits for the server before it sends the body. The server answers `100 Continue` only when the request passed every check that needs no body: the route, the credentials and the declared `Content-Length` against `max_body_bytes`. Otherwise the refusal arrives first, and the body never leaves the client:

| Request head | First answer |
| --- | --- |
| No credentials | `401` |
| `Content-Length` above `max_body_bytes` | `413` |
| Everything in order | `100 Continue` |

A proxy that answers `100 Continue` itself makes the client send the body anyway. A proxy that buffers the request reads the whole body before it passes the request on: a 20 MB upload that the server refuses with `413` is sent in full first. Let the proxy stream request bodies, and the refusal reaches the client after a few megabytes, as a status and not a reset.

The server has no timeout of its own for a body that stops arriving: it waits as long as the client keeps the connection open. Close a stalled upload in the proxy. The server then logs the request as `400` with an unreadable body.

## Compression

The server neither compresses responses nor inflates requests. tower-http's layers do both, outside the server. `max_body_bytes` counts the inflated body. A gzip body of a few kilobytes that inflates to 3 MB gets `413` from a server with a limit of 1 MB, so a small compressed request cannot fill the memory of the server.

## Run it

This program serves the API for a web app on another site, with gzip both ways and a limit of 1 MB. It sends the preflight of a browser from two sites, then two uploads compressed with gzip:

```console
$ cargo run --package shop --example deploy
preflight: a page on https://app.example.com sends the cookie
preflight: a page on https://elsewhere.example does not send the cookie
upload:    60 bytes of gzip, 127 bytes inflated
answer:    201 Created in gzip
upload:    2970 bytes of gzip, 3000027 bytes inflated
answer:    413 Payload Too Large in gzip
```

## The program

```rust
{{#include ../../../examples/shop/examples/deploy.rs}}
```

Next: [observability](observability.md).
