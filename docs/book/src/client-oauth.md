# OAuth2

Getting an OAuth2 token is a small protocol of its own. You don't have to implement it: the client has helper methods for each flow that a security scheme declares. They need the `oauth` feature of Honig.

On this page `<s>` stands for the name of the scheme. For a scheme called `oauth2` the method `authorize_<s>` is `authorize_oauth2`.

## Client credentials and device authorization

For a client credentials flow, `authorize_<s>` fetches the token. That's the whole flow.

A device authorization flow (OpenAPI 3.2) is the one you know from TVs and command line tools: the program shows a code, the user types it on another device, and the program polls until they did. The catalog of the tutorial has only an API key, so this example is another API whose `oauth2` scheme declares such a flow:

```yaml
{{#include ../../../tests/fixtures/v32/shop.yaml:device-flow}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_shop/client.rs:device-flow}}
```

Once the poll returns `Ready`, the token is the credential of the client. Your next call just works.

## The other flows

The authorization code flow has a recipe of its own: [Sign in with OAuth2](recipe-oauth.md).

| Flow | Methods |
|---|---|
| Authorization code (PKCE) | `Client::authorization_url_<s>(client_id, ..., &pkce)` and then `exchange_code_<s>(client_id, secret, code, redirect_uri, &pkce)` |
| Password | `authorize_password_<s>(client_id, secret, user, password, scopes)` |
| Implicit | `Client::implicit_url_<s>(client_id, ...)` |
| Refresh | `refresh_<s>(client_id, secret, refresh_token)` |
| OpenID Connect and RFC 8414 | `discover_<s>()` returns the token, authorization and device endpoints |

Every helper accepts the client ID first and the secret second, so you never have to look up the order.

## Scopes

A scheme with scopes has a scope enum, and its helpers accept the scopes as that enum, such as `&[ops::AccountScope::OrdersRead]`. A scope that the description doesn't list doesn't compile. No more typos in scope strings.
