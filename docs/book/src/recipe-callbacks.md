# Send and receive a callback

Use this when the server must tell a client that something happened, after a request or without one.

"Call me back when it's done." A callback is a request that the server sends to a URL of the client. A webhook is the same without a first request. Honig generates both sides for each: `api::WebhookClient` sends and the `api::webhooks::Api` trait receives.

```mermaid
sequenceDiagram
    participant partner as Partner
    participant shop as Shop
    partner->>shop: createExport with notify=URL
    shop-->>partner: 202 Accepted with the export ID
    Note over shop: builds the file
    shop->>partner: exportReady callback to URL
    partner-->>shop: 204 No Content
```

An export of the catalog takes minutes, so `createExport` answers `202` before the file exists. Without a callback the partner would poll until the file is built. The catalog declares the callback `exportReady` on `createExport`:

```yaml
{{#include ../../../examples/shop/internal.yaml:callback}}
```

## Find the URL

The URL of a callback comes from the request that declares it. The catalog notifies the URL in the `notify` parameter when the file is built. `export_ready_url` returns that URL:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:callback}}
```

The function also takes an `api::Exchange` when the expression reads more than the parameters: the URL, the method or the response. This one reads only the `notify` parameter.

## Send it

`WebhookClient` has one method per callback and per webhook. The method is named after the callback: `export_ready`. When two operations declare a callback of one name, the operation comes first: `create_export_export_ready`. The HTTP method joins the name only when one callback has two. Its first argument is the URL. [Find the URL](#find-the-url) computes it from the first request.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:send}}
```

The body carries the ID that the `202` answered, so the partner knows which export is ready, and the URL to download it from.

`sender` signs each callback as [Verify a signature over the body](authentication.md#verify-a-signature-over-the-body) shows. A client chooses the URL, so `sender` refuses one that is not `https` or resolves to a private, loopback or link-local address. Else a partner could make the shop call its own network.

## Receive it

Receiving feels just like writing a server. A receiver implements `api::webhooks::Api` as a server implements `api::Api`. `api::webhooks::serve(receiver, api::webhooks::Webhook::ExportReady)` returns the server of that one callback. `api::webhooks::Webhook` has one variant per webhook and per callback of an operation, so a typo does not compile. It answers at whatever URL you mount it on:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:receive}}
```

The receiver verifies the signature in a layer, so a changed body or a replayed request is refused. The `security` of the description applies to the callback too. So the sender also sets a token with `with_bearer`, and the receiver verifies it.

Next: [run the client in the browser](recipe-browser.md).
