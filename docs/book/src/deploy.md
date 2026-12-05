# Deploy

Serve the API over TLS yourself, or put a proxy such as nginx in front of it. This page shows both, with client certificates for `mutualTLS`. To serve routes of your own beside the API, see [Adapters](adapters.md#serve-with-axum).

## TLS in the process

`tokio-rustls` does the handshake and `hyper-util` serves each connection. `auto` speaks HTTP/2 and HTTP/1.1 by ALPN on one port, and `serve_connection_with_upgrades` keeps WebSockets working. `axum::serve` does not take a TLS listener, so the accept loop inserts the address of the client by hand, where `honig::peer` finds it.

The same handshake verifies client certificates. The verifier accepts a certificate signed by the CA of your clients. `allow_unauthenticated` lets a client without a certificate connect for the operations of the other schemes. The accept loop then sets the headers that a TLS terminator in front would set, so one `verify_` method of the `mutualTLS` scheme serves both deployments:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/deploy.rs:tls}}
```

The handshake already checked the signature and the dates. The loop only maps a verified certificate to its subject, here by its SHA-256 digest. It removes the copies of those headers that a client sent, so a client cannot vouch for itself.

## A web app on another site

A web app at `https://app.example.com` that calls the API at `https://api.example.com` signs in with the session cookie. A browser sends that cookie across sites only when both allow it:

- The cookie has `SameSite=None; Secure`. `SameSite=Lax` or `Strict` keeps it to requests from the site of the API.
- The answer allows credentials for the origin of the web app. `CorsLayer::permissive()` answers `*`, which a browser does not accept with credentials, so list the origins:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/cookies.rs:cors}}
```

## nginx in front

nginx ends TLS and passes plain HTTP to the server:

```nginx
server {
    listen 443 ssl;
    http2 on;
    ssl_certificate     /etc/nginx/server.pem;
    ssl_certificate_key /etc/nginx/server.key;

    # Above the `max_body_bytes` of the server, so the server answers 413 with your error schema.
    client_max_body_size 20m;

    location / {
        proxy_pass http://127.0.0.1:3000;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        # An event stream arrives event by event, not in one piece at the end.
        proxy_buffering off;
        # WebSockets.
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
    }
}

map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}
```

- **`proxy_buffering off`**: nginx buffers a response by default, so a client receives every event of a stream at once when it ends.
- **`client_max_body_size`**: a larger body gets nginx's own HTML `413`, not the JSON of your error schema.
- **`X-Forwarded-For`**: the address of the connection is the proxy's. A layer of yours reads this header from a proxy that you trust and inserts a `honig::ClientAddr`, which `honig::peer` returns first.

### Client certificates through nginx

nginx verifies the certificate and reports the result in headers. The `verify_` method of [Authentication](authentication.md#verify-a-client-certificate) reads them:

```nginx
ssl_client_certificate /etc/nginx/clients-ca.pem;
ssl_verify_client optional;

location / {
    # Set here, these replace any copy that the client sent itself.
    proxy_set_header X-Client-Verify  $ssl_client_verify;
    proxy_set_header X-Client-Subject $ssl_client_s_dn;
    proxy_pass http://127.0.0.1:3000;
}
```

`optional` lets a client without a certificate connect for the operations of the other schemes. `proxy_set_header` replaces a header of the same name, so a client cannot vouch for itself.

## Large uploads

A client that sends `Expect: 100-continue` waits for the server before it sends the body. The server answers `100 Continue` only when the request passed every check that needs no body: the route, the credentials and the declared `Content-Length` against `max_body_bytes`. Otherwise the refusal arrives first, and the body never leaves the client:

| Request head | First answer |
| --- | --- |
| No credentials | `401` |
| `Content-Length` above `max_body_bytes` | `413` |
| Everything in order | `100 Continue` |

nginx answers `100 Continue` itself, so behind it the client sends the body anyway. With the default `proxy_request_buffering on`, nginx reads the whole body before it passes the request on: a 20 MB upload that the server refuses with `413` is sent in full first. With `proxy_request_buffering off;` nginx streams the body, and the refusal reaches the client after a few megabytes, as a status and not a reset:

```nginx
location / {
    proxy_pass http://127.0.0.1:3000;
    proxy_http_version 1.1;
    # Stream request bodies, so a refusal arrives before the upload ends.
    proxy_request_buffering off;
    # Close an upload that stalls for this long.
    client_body_timeout 30s;
}
```

The server has no timeout of its own for a body that stops arriving: it waits as long as the client keeps the connection open. `client_body_timeout` closes such an upload in nginx, without a status to the client. The server then logs the request as `400` with an unreadable body.

## Compression

The server neither compresses responses nor inflates requests. tower-http's layers do both, outside the server:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/compression.rs:compression}}
```

`max_body_bytes` counts the inflated body. A gzip body of a few kilobytes that inflates to 3 MB gets `413` from a server with a limit of 1 MB, so a small compressed request cannot fill the memory of the server.

Next: [observability](observability.md).
