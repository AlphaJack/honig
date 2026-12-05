# Request handling

Find out what the server or the client does on its own in a given case.

What the server and the client do by themselves, step by step and case by case.

## The steps of a request

{{#include generated/server-steps.md}}

[Credentials in a layer](authentication.md#read-credentials-in-a-layer) explains `PassedSecurity` and `Secured`.

## What a handler gets in its `security` argument

{{#include generated/verified.md:5:}}

## The `WWW-Authenticate` header

You don't write this header. Every `401` of an operation contains `WWW-Authenticate` with a challenge for its `http` schemes (`Bearer`, `Basic`). That includes a `401` that your handler returns.

An `apiKey` or `mutualTLS` scheme has no HTTP authentication scheme for a challenge. A `401` for such a scheme has no `WWW-Authenticate`.

## Range requests

{{#include generated/ranges.md}}

## How a stream of events reconnects

The stream behaves as the `EventSource` of a browser does. `ItemStream` is its type.

{{#include generated/reconnect.md:5:}}

Next: [server options](server-options.md).
