# Send and receive a callback

"Call me back when it's done." A callback is a request that the server sends to a URL of the client. A webhook is the same without a first request. Honig generates both sides for each: `api::WebhookClient` sends and the `api::Webhooks` trait receives.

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
{{#include ../../../examples/shop/openapi.yaml:callback}}
```

## Find the URL

The URL of a callback comes from the request that declares it. The catalog notifies the URL in the `notify` parameter when a client adds a product. `product_created_url` returns that URL:

```yaml
{{#include ../../../examples/shop/openapi.yaml:callback}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:callback}}
```

`api::Exchange` contains what an expression can refer to beyond the parameters: the URL, the method and the response. This expression needs none of them, so the default is enough. [Send and receive a callback](recipe-callbacks.md) shows the whole round trip.

## Send it

`WebhookClient` has one method per callback and per webhook. The method is named after the operation and the callback: `create_product_product_created`. The HTTP method joins the name only when one callback has two. Its first argument is the URL. [Find the URL](#find-the-url) computes it from the first request.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:send}}
```

The body is a `ProductRequest`, because a callback is a request and `id` is `readOnly`.

## Receive it

Receiving feels just like writing a server. A receiver implements `api::Webhooks` as a server implements `api::Api`. `api::webhook(receiver, api::Webhook::CreateProductProductCreated)` returns the server of that one callback. `api::Webhook` has one variant per webhook and per callback of an operation, so a typo does not compile. It answers at whatever URL you mount it on:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:receive}}
```

The `security` of the description applies to the callback too. So the sender sets a key with `with_api_key`, and the receiver verifies it.
