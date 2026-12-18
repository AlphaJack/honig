# AsyncAPI

Look up what Honig generates from an AsyncAPI 3.0 or 3.1 description beside your OpenAPI description. It generates the channels of `ws` and `wss` servers as WebSockets, and those of `http` and `https` servers as OpenAPI operations:

| AsyncAPI | Generated HTTP operation |
|---|---|
| Channel `address` | Path, its parameters path parameters |
| Operation `bindings.http.method` | Method: `POST` for what the server receives and `GET` for what it sends when the binding gives none |
| Operation `bindings.http.query` | One query parameter per property |
| Message that the server receives | Request body |
| Its `reply` | Response of the `bindings.http.statusCode` of each reply message, `200` when it gives none |
| Message `headers` and `bindings.http.headers` | Header parameters of a request, headers of a reply |
| Messages that the server sends | `200` response streamed as JSON lines, or as `text/event-stream` events with the message as `data` |
| Neither a reply nor a sent message | `204` response |

A document describes one application. An operation that answers with a `reply` shows it is the server. One that only sends with a `reply` shows it is the client: its `send` is then what the server receives, for HTTP and WebSocket channels alike.

## What Honig leaves out

`cargo honig generate` warns about each part that it leaves out.

| Part | Applies to |
|---|---|
| Servers of other protocols, such as `mqtt` or `kafka` | All |
| A schema format other than JSON Schema, such as Avro: the payload is any JSON value | All |
| A security scheme that no HTTP request carries, such as `userPassword` or `X509` | All |
| The `security` of a server other than the first of the channel that lists one: requests check the first | All |
| A correlation ID outside the payload | WebSocket |
| A handshake method other than `GET` | WebSocket |
| Message headers | WebSocket |
| Messages that one frame can't tell apart | WebSocket |
| The `address` of a reply: it goes back on the connection of its request | WebSocket |
| A `send` of the server with a method other than `GET`: the application makes that request | HTTP |
| The `reply` to a message that the server sends | HTTP |
| A `send` of the server with the method of a `receive` that replies | HTTP |
| A streamed message that is neither JSON nor `text/event-stream` | HTTP |

Next: [troubleshooting](troubleshooting.md).
