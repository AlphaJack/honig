# OAuth2

The client has helper methods for each OAuth2 flow that a security scheme declares. They need the `oauth` feature of Honig. `<s>` below is the name of the scheme.

## Client credentials and device authorization

`authorize_<s>` fetches the token of a client credentials flow.

A device authorization flow (OpenAPI 3.2) shows a code to the user and then polls. The catalog of the tutorial has only an API key. This example is another API whose `oauth2` scheme declares such a flow:

```yaml
{{#include ../../../tests/fixtures/v32/shop.yaml:device-flow}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_shop/client.rs:device-flow}}
```

## The other flows

| Flow | Methods |
|---|---|
| Authorization code (PKCE) | `Client::authorization_url_<s>(client_id, ..., &pkce)` and then `exchange_code_<s>(client_id, secret, code, redirect_uri, &pkce)` |
| Password | `authorize_password_<s>(client_id, secret, user, password, scopes)` |
| Implicit | `Client::implicit_url_<s>(client_id, ...)` |
| Refresh | `refresh_<s>(client_id, secret, refresh_token)` |
| OpenID Connect and RFC 8414 | `discover_<s>()` returns the token, authorization and device endpoints |

Every helper accepts the client ID first and the secret second. The two arguments stay in one position for every flow.

## Scopes

A scheme with scopes has a scope enum. Its helpers accept the scopes as that enum, such as `&[ops::PatScope::OrdersRead]`. A scope that the description does not list does not compile.
