# Serve a web app on another site, behind a proxy

In this example we serve the API for a web app on another site, with gzip both ways and a limit on the body. The rest of the page lists what a proxy that ends TLS in front of the server must do for it.

## Run it

The program sends a browser's preflight from two sites, then two uploads compressed with gzip to a server with a body limit:

```console
{{#include generated/run/deploy.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/deploy.rs}}
```

## What the proxy sets

- **A body limit above `max_body_bytes`.** Then the server rejects a larger body with `413` in your error schema. A proxy with a lower limit answers with its own error page.
- **No buffering of responses.** A buffering proxy delivers all of a stream's events at once when it ends.
- **`X-Forwarded-For`.** The proxy writes the client's address into it. [Find the client behind a proxy](layers.md#find-the-client-behind-a-proxy) shows the layer that parses it.

## Client certificates through the proxy

For `mutualTLS` the proxy verifies the certificate against your clients' CA and reports the result in headers, such as `X-Client-Verify`, which the `verify_` method of [Verify a client certificate](authentication.md#verify-a-client-certificate) checks. The proxy also adds a secret that only it and the server know, such as `X-Proxy-Secret`, and removes any copy of these headers that the client sent. Without the secret a client that reaches the server another way could vouch for itself. It also lets a client without a certificate connect, for the operations that other schemes protect.

## A web app on another site

A web app at `https://app.example.com` that calls the API at `https://api.example.com` signs in with the session cookie. A browser sends that cookie across sites only when both allow it:

- The cookie has `SameSite=None; Secure`. `SameSite=Lax` or `Strict` keeps it to requests from the API's site.
- The answer allows credentials for the web app's origin. `CorsLayer::permissive()` answers `*`, which a browser does not accept with credentials, so list the origins, as [the program](#the-program) does.

## Large uploads

A client that sends `Expect: 100-continue` waits for the server before it sends the body. The server answers `100 Continue` only when the route, the credentials and the declared `Content-Length` pass. Otherwise its `401` or `413` arrives first, and the body never leaves the client.

A proxy that answers `100 Continue` itself, or that buffers the request, makes the client send the whole body first. Let the proxy stream request bodies, so a rejection reaches the client after a few megabytes, as a status and not a reset.

The server has no timeout for a body that stops arriving: it waits as long as the client keeps the connection open. Close a stalled upload in the proxy. The server then logs the request as `400` with an unreadable body.

## Compression

The server neither compresses responses nor inflates requests: tower-http's layers do both, outside the server, as in the program. `max_body_bytes` counts the inflated body, so the small upload that inflates past the limit gets `413` and cannot fill the server's memory. A compressed body that reaches the server without the layer gets `415` with `Accept-Encoding: identity`.

Next: [record each request and trace it across services](observability.md).
