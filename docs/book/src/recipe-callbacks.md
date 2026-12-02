# Send and receive a callback

"Call me back when it's done." A callback is a request that the server sends to a URL of the client. A webhook is the same without a first request. Honig generates both sides for each: `api::WebhookClient` sends and the `api::webhooks::Api` trait receives.

```mermaid
sequenceDiagram
    participant partner as Partner
    participant shop as Shop
    partner->>shop: createProduct with notify=URL
    shop-->>partner: 201 Created
    shop->>partner: productCreated callback to URL
    partner-->>shop: 204 No Content
```

The catalog declares the callback `productCreated` on `createProduct`:

```yaml
{{#include ../../../examples/shop/internal.yaml:callback}}
```

## Find the URL

The URL of a callback comes from the request that declares it. The catalog notifies the URL in the `notify` parameter when a client adds a product. `product_created_url` returns that URL:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:callback}}
```

The function also takes an `api::Exchange` when the expression reads more than the parameters: the URL, the method or the response. This one reads only the `notify` parameter.

## Send it

`WebhookClient` has one method per callback and per webhook. The method is named after the callback: `product_created`. When two operations declare a callback of one name, the operation comes first: `create_product_product_created`. The HTTP method joins the name only when one callback has two. Its first argument is the URL. [Find the URL](#find-the-url) computes it from the first request.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:send}}
```

The body is a `ProductRequest`, because a callback is a request and `id` is `readOnly`.

## Receive it

Receiving feels just like writing a server. A receiver implements `api::webhooks::Api` as a server implements `api::Api`. `api::webhooks::serve(receiver, api::webhooks::Webhook::ProductCreated)` returns the server of that one callback. `api::webhooks::Webhook` has one variant per webhook and per callback of an operation, so a typo does not compile. It answers at whatever URL you mount it on:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:receive}}
```

The `security` of the description applies to the callback too. So the sender sets a token with `with_bearer`, and the receiver verifies it.
