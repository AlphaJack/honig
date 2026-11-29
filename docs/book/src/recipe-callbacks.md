# Send and receive a callback

A callback is a request that the server sends to a URL of the client. A webhook is the same without a first request. Honig generates both sides for each: `api::WebhookClient` sends and the `api::Webhooks` trait receives.

The catalog declares the callback `productCreated` on `createProduct`:

```yaml
{{#include ../../../examples/shop/openapi.yaml:callback}}
```

## Send it

`WebhookClient` has one method per callback and per webhook. The method is named after the operation, the callback and the HTTP method: `create_product_product_created_post`. Its first argument is the URL. [Find the URL of a callback](client.md#find-the-url-of-a-callback) computes it from the first request.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:send}}
```

The body is a `ProductRequest`, because a callback is a request and `id` is `readOnly`. It is an `Option`, because the description does not mark the body as `required`.

## Receive it

A receiver implements `api::Webhooks` as a server implements `api::Api`. `api::webhook(receiver, "productCreated")` returns the server of that one callback. It answers at whatever URL you mount it on:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/webhooks.rs:receive}}
```

The `security` of the description applies to the callback too. So the sender sets a key with `with_api_key` and the receiver verifies it.
