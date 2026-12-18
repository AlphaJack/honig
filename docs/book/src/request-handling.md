# Request handling

Find out what the server or the client does on its own in a given case.

## The steps of a request

```mermaid
flowchart TD
    request(["Request"]) --> outer["1: Outer layers"]
    outer --> routing["2: Routing"]
    routing --> credentials["3: Credentials: your verify_ methods"]
    credentials --> operation["4: Operation layers"]
    operation --> body["5: Body"]
    body --> decoding["6: Decoding and parsing"]
    decoding --> handler["7: Your handler"]
    handler --> response(["8: Response"])
    routing -. "400, 404, 405, 501" .-> rejection(["Rejection in your error schema"])
    credentials -. "401, 403" .-> rejection
    operation -. "ApiError" .-> rejection
    body -. "406, 413" .-> rejection
    decoding -. "400, 415" .-> rejection
    handler -. "ApiError, 426, 500" .-> rejection
```

Your code runs in steps 3 and 7, and in the layers that you add. Everything else is Honig.

{{#include generated/server-steps.md}}

[Get the credentials in a layer](authentication.md#get-the-credentials-in-a-layer) explains `SecurityRequirement` and `Presents`.

## What a handler gets in its `security` argument

{{#include generated/granted.md:5:}}

## The `WWW-Authenticate` header

You don't write this header. Every `401` from an operation contains `WWW-Authenticate` with a challenge for its `http` schemes (`Bearer`, `Basic`). That includes a `401` that your handler returns.

An `apiKey` or `mutualTLS` scheme has no HTTP authentication scheme for a challenge. A `401` for such a scheme has no `WWW-Authenticate`.

## Range requests

{{#include generated/ranges.md}}

## How a stream of events reconnects

The stream behaves as a browser's `EventSource` does. `ItemStream` is its type.

{{#include generated/reconnect.md:5:}}

Next: [server options](server-options.md).
