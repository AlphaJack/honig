# Sign in a command line tool with the device flow

In this example a staff member signs in to the shop's command line tool with the device flow, then a token source picks a token per operation. The shop runs in memory: its public API is the authorization server.

## Run it

```console
{{#include generated/run/oauth.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/oauth.rs}}
```

## The functions of a scheme

Each security scheme with OAuth2 flows gets a module of functions: `api::oauth::<s>`, where `<s>` is the scheme's name in snake case. They need Honig's `client` and `base64` features.

Each function accepts your program's registration as `api::OAuthClient`: `OAuthClient::new(client_id)` for a public client, plus `.with_secret(secret)` for a confidential one. A function that calls the authorization server also accepts `&api::Client` and sends through its transport, not its credentials. It returns the token and changes no client. Give the token to the client with the scheme's setter: `client.with_account(token.access_token)`.

## Get a token with client credentials or a device code

For a client credentials flow, `client_credentials(&client, &app, scopes)` fetches the token. The app needs its secret.

In a device authorization flow (OpenAPI 3.2) the program shows a code, the user types it on another device, and `exchange_device_access_token` polls until they did, as above. It waits the interval that the server gives and 5 seconds more after each `slow_down`. A denied or expired code ends it with an error.

## Use the other flows

The authorization code flow has an example of its own: [Sign in with OAuth2](recipe-oauth.md).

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

A token expires, so the setter also accepts a token source: the client asks it before each request that needs the scheme. Usually you want `refreshing`, which returns a `honig::Refreshing` that renews the token before it expires, with one renewal for all requests that wait; the [recipe](recipe-oauth.md#refresh-the-token) uses it. The program's other source is a closure that gets the operation and returns a token for it, passed as `honig::Credential::source(source)`. A type of your own becomes a source when it implements [`TokenSource`](https://docs.rs/honig/latest/honig/trait.TokenSource.html) and returns a [`honig::Pending`](https://docs.rs/honig/latest/honig/type.Pending.html) future.

Next: [retries and caching](client-retries.md).
