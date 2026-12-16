# Push changes over a WebSocket

Use this when the server sends messages whenever something happens, and the client asks questions on the same connection.

A feed of server-sent events goes one way: the client can't ask anything on it. A WebSocket goes both ways. Honig reads its channels from an AsyncAPI 3 description, beside your OpenAPI description. Both go in the same module: one server serves the paths and the channels, and one client calls both.

```mermaid
sequenceDiagram
    participant tool as Staff tool
    participant shop as Shop
    tool->>shop: GET /products/live, Upgrade: websocket
    shop-->>tool: 101 Switching Protocols
    tool->>shop: lookup 0
    shop-->>tool: found 0, no product
    Note over shop: POST /products creates a jar
    shop-->>tool: created Acacia honey
```

The staff tools of the shop follow the catalog live. They open `/products/live`, look up a product by its ID and get each product that is created or deleted.

## Run it

```console
{{#include generated/run/websocket.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/websocket.rs}}
```

## Describe the channel

The channel lists its messages. An operation that the server receives answers the client with its `reply`, and an operation that it sends pushes a message unasked. A message refers to the schemas of the OpenAPI description by its file name, so a product is the same type on both:

```yaml
{{#include ../../../examples/shop/live.yaml:channel}}
```

Add the file to the `descriptions` of the module:

```toml
{{#include ../../../examples/shop/Cargo.toml:live}}
```

The `address` of the channel is a path after the base URL, as the paths of the OpenAPI description are. Honig generates the channels whose server has the protocol `ws` or `wss`. A message is JSON in a text frame unless its `contentType`, or the `defaultContentType` of the description, says otherwise.

## Sign the handshake

The handshake is an HTTP request, so it carries a credential as one does. The server of the channel lists its `security`, and the scheme has the name of the shop's scheme in `internal.yaml`:

```yaml
{{#include ../../../examples/shop/live.yaml:security}}
```

```yaml
{{#include ../../../examples/shop/live.yaml:scheme}}
```

The generated server checks the handshake with the same `verify_bearer` as the HTTP operations: no token gets 401, a missing scope 403. Honig reads the `http`, `httpApiKey`, `oauth2` and `openIdConnect` schemes. It warns about one that no HTTP request carries, such as a broker's user and password. A browser can't set headers on a WebSocket, so a web page sends a cookie or a token in the query instead.

The handshake is the request of an operation of its own: `CatalogSocket` of `ops::Operation`. It passes the operation layers as any request does, so the shop's rate limit counts connections too. A plain `GET` to the address gets `426 Upgrade Required`.

## Accept the connection

The `Api` trait gets a type and a method per channel. `catalog_socket` gets the request of its handshake, as a handler does: its parameters, who sent it, and `req.sender`, which pushes messages at any time from any task. It returns the state of one connection, or refuses with an `ApiError`. The shop starts a task that pushes each change of the catalog:

```rust
{{#include ../../../examples/shop/src/internal.rs:socket}}
```

## Answer and push

`api::server::CatalogSocket` has one method per operation that the server receives, named after it: `look_up_product` returns the reply to a `Lookup`:

```rust
{{#include ../../../examples/shop/src/internal.rs:watcher}}
```

An `Err(CloseFrame)` from a method closes the connection with its code. Honig answers pings and the close: [`honig::websocket`](https://docs.rs/honig/latest/honig/websocket/index.html) lists what a socket does for you.

## Serve it

Over HTTP/1.1 the connection leaves HTTP after `101 Switching Protocols`. The program wraps the server in `HyperUpgrades`, which hands that connection to the socket under hyper or axum. It needs the `hyper` feature.

Over HTTP/2 and HTTP/3 a WebSocket is a stream of an extended `CONNECT` (RFC 8441 and RFC 9220), and needs no upgrade. Turn it on in hyper's HTTP/2 builder with `enable_connect_protocol`.

## Open it from the client

`open_catalog` opens the channel at the client's base URL. `with_bearer` signs its handshake, and each reconnect, as it signs the HTTP requests. Without a token the client does not send the handshake.

The client has one method per message that it sends: `look_up_product` sends a `Lookup` and waits for its reply. `recv` returns the next message that the server pushed. The connection opens again after it drops, by default up to 5 times. `set_reconnect` changes that with a [`Reconnect`](https://docs.rs/honig/latest/honig/websocket/struct.Reconnect.html).

Next: [run the client in the browser](browser.md).
