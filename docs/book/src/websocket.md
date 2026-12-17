# Chat over a WebSocket

Use this when both sides send messages whenever they want, on one connection.

A feed of server-sent events goes one way: the client can't ask anything on it. A WebSocket goes both ways. Honig reads its channels from an AsyncAPI 3 description, beside your OpenAPI description. Both go in the same module: one server serves the paths and the channels, and one client calls both.

```mermaid
sequenceDiagram
    participant shopper as Shopper
    participant shop as Shop
    participant staff as Staff
    shopper->>shop: GET /support, Upgrade: websocket
    shop-->>shopper: 101 Switching Protocols
    shopper->>shop: question
    shop-->>shopper: received 0
    staff->>shop: POST /support/questions/0/answer
    shop-->>shopper: answer to 0
```

The shop has a support chat. A shopper who signed in opens `/support` and asks a question. The staff answer it through the internal API, and the shop pushes the answer to the shopper.

## Run it

```console
{{#include generated/run/websocket.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/websocket.rs}}
```

## Describe the channel

The channel lists its messages. An operation that the server receives answers the client with its `reply`, and an operation that it sends pushes a message unasked:

```yaml
{{#include ../../../examples/shop/support.yaml:channel}}
```

Add the file to the `descriptions` of the module:

```toml
{{#include ../../../examples/shop/Cargo.toml:support}}
```

The `address` of the channel is a path after the base URL, as the paths of the OpenAPI description are. Honig generates the channels whose server has the protocol `ws` or `wss`. A message is JSON in a text frame unless its `contentType`, or the `defaultContentType` of the description, says otherwise.

## Sign the handshake

The handshake is an HTTP request, so it carries a credential as one does. The server of the channel lists its `security`, and the scheme has the name of the shop's scheme in `public.yaml`:

```yaml
{{#include ../../../examples/shop/support.yaml:security}}
```

```yaml
{{#include ../../../examples/shop/support.yaml:scheme}}
```

The generated server checks the handshake with the same `verify_session` as the HTTP operations: no session gets 401. Honig reads the `http`, `httpApiKey`, `oauth2` and `openIdConnect` schemes. It warns about one that no HTTP request carries, such as a broker's user and password. A browser can't set headers on a WebSocket, so a web page sends a cookie or a token in the query. The shop's cookie is `SameSite=Lax`, so a page of another site can't open the chat as the shopper.

The handshake is the request of an operation of its own: `SupportSocket` of `ops::Operation`. It passes the operation layers as any request does, so the shop's rate limit counts connections too. A plain `GET` to the address gets `426 Upgrade Required`.

## Accept the connection

The `Api` trait gets a type and a method per channel. `support_socket` gets the request of its handshake, as a handler does: its parameters, who sent it, and `req.sender`, which pushes messages at any time from any task. It returns the state of one connection, `SupportSocket`, or refuses with an `ApiError`. The shop keeps the sender of each shopper:

```rust
{{#include ../../../examples/shop/src/public.rs:socket}}
```

A connection that needs no state of its own has `type SupportSocket = ();`.

## Answer and push

`Api` also gets one method per operation that the server receives, named after it. It gets the state of the connection beside the message, and returns the reply: `ask_question` answers a `Question` with the shopper of the chat:

```rust
{{#include ../../../examples/shop/src/public.rs:ask}}
```

The `Chat` drops when its connection ends, so its `Drop` takes the shopper out of the chat, unless a newer connection replaced it:

```rust
{{#include ../../../examples/shop/src/public.rs:chat}}
```

The staff answer with `POST /support/questions/{questionId}/answer` of the internal API. Its handler pushes with the sender of the shopper who asked:

```rust
{{#include ../../../examples/shop/src/internal.rs:answer}}
```

An `Err` from a method closes the connection with its code. A method with a reply returns `Close<R>`: a `CloseFrame` converts into it, and [`Close::after`](https://docs.rs/honig/latest/honig/websocket/struct.Close.html#method.after) sends a reply before the close, as a server that refuses a login does. Honig answers pings and the close: [`honig::websocket`](https://docs.rs/honig/latest/honig/websocket/index.html) lists what a socket does for you.

## Serve it

Over HTTP/1.1 the connection leaves HTTP after `101 Switching Protocols`. The program wraps the server in `HyperUpgrades`, which hands that connection to the socket under hyper or axum. It needs the `hyper` feature.

Over HTTP/2 and HTTP/3 a WebSocket is a stream of an extended `CONNECT` (RFC 8441 and RFC 9220), and needs no upgrade. Turn it on in hyper's HTTP/2 builder with `enable_connect_protocol`.

## Open it from the client

`open_support` opens the channel at the client's base URL. `with_session` signs its handshake, and each reconnect, as it signs the HTTP requests. Without a session the client does not send the handshake.

The client has one method per message that it sends: `ask_question` sends a `Question` and waits for its reply. `recv` returns the next message that the server pushed. The connection opens again after it drops, by default up to 5 times. `set_reconnect` changes that with a [`Reconnect`](https://docs.rs/honig/latest/honig/websocket/struct.Reconnect.html). The server has none of the state of the old connection, so `recv` then returns [`ClientError::Reconnected`](https://docs.rs/honig/latest/honig/enum.ClientError.html#variant.Reconnected) once: send again what set it up, such as a subscription.

Next: [run the client in the browser](browser.md).
