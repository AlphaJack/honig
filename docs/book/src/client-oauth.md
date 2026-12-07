# OAuth2

Get an OAuth2 token for the client from an authorization server.

Each security scheme with OAuth2 flows gets a module of functions: `api::oauth::<s>`, where `<s>` is the name of the scheme in snake case. They need the `client` and `base64` features of Honig.

Each function accepts the registration of your program as `api::OAuthClient`: `OAuthClient::new(client_id)` for a public client, plus `.with_secret(secret)` for a confidential one. A function that calls the authorization server also accepts `&api::Client` and sends through its transport, not its credentials. It returns the token and changes no client. Give the token to the client with the setter of the scheme: `client.with_account(token.access_token)`.

## Get a token with client credentials or a device code

For a client credentials flow, `client_credentials(&client, &app, scopes)` fetches the token. The app needs its secret.

In a device authorization flow (OpenAPI 3.2) the program shows a code, the user types it on another device, and `device_wait` polls until they did. The staff of the honey shop sign in to their command line tool this way. The scheme `staff` of the internal API declares the flow:

```yaml
{{#include ../../../examples/shop/internal.yaml:device-flow}}
```

```rust
{{#include ../../../tests/e2e/tests/internal/main.rs:device-flow}}
```

`device_wait` waits the interval that the server gives and 5 seconds more after each `slow_down`. A denied or expired code ends it with an error. The token goes to a client with `with_staff`.

## Use the other flows

The authorization code flow has a recipe of its own: [Sign in with OAuth2](recipe-oauth.md).

| Flow | Functions |
|---|---|
| Authorization code (PKCE) | `authorization_url(&app, ..., &pkce)` and then `exchange_code(&client, &app, code, redirect_uri, &pkce)` |
| Password | `password(&client, &app, user, password, scopes)` |
| Implicit | `implicit_url(&app, ...)` |
| Refresh | `refresh(&client, &app, refresh_token)` once, or `refreshing(&client, app, token)` for a source that renews it |
| OpenID Connect and RFC 8414 | `discover(&client)` returns the token, authorization and device endpoints in an `honig::AuthMetadata` |

A URL function sends nothing, so it accepts no `api::Client`.

## Ask for scopes

A scheme with scopes has a scope enum, and its functions accept the scopes as that enum, such as `&[ops::AccountScope::OrdersRead]`. A scope that the description doesn't list doesn't compile.

## Refresh a token that expires

The setter accepts a token source in place of a token. The client asks the source before each request that needs the scheme, and the source gets the operation. `refreshing` returns one source, a `honig::Refreshing`: it renews the token before it expires, and concurrent requests share one renewal. The [recipe](recipe-oauth.md#refresh-the-token) shows it. A function or closure that takes `ops::Operation` and returns a future of the token is a [`TokenSource`](https://docs.rs/honig/latest/honig/trait.TokenSource.html), such as one token per operation. A type of your own implements `token` and returns its future boxed as a [`honig::Pending`](https://docs.rs/honig/latest/honig/type.Pending.html). Pass it as `honig::Credential::source(source)`. The source matches on the operation, so a misspelt or renamed operation does not compile:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:token-source}}
```

The webhook client asks its sources with `ops::WebhookOperation`.

Next: [retries and caching](client-retries.md).
