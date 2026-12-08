# OAuth2

In this example a member of the staff signs in to a command line tool of the shop with the device flow, then a token source picks a token per operation. The shop runs in memory: its public API is the authorization server.

## Run it

```console
$ cargo run --package shop --example oauth
open:     https://shop.example.com/device and enter the code
typed:    ann agreed
imported: 1 line as ann
source:   a token for list_products
source:   a token for export_products
```

## The program

```rust
{{#include ../../../examples/shop/examples/oauth.rs}}
```

## The functions of a scheme

Each security scheme with OAuth2 flows gets a module of functions: `api::oauth::<s>`, where `<s>` is the name of the scheme in snake case. They need the `client` and `base64` features of Honig.

Each function accepts the registration of your program as `api::OAuthClient`: `OAuthClient::new(client_id)` for a public client, plus `.with_secret(secret)` for a confidential one. A function that calls the authorization server also accepts `&api::Client` and sends through its transport, not its credentials. It returns the token and changes no client. Give the token to the client with the setter of the scheme: `client.with_account(token.access_token)`.

## Get a token with client credentials or a device code

For a client credentials flow, `client_credentials(&client, &app, scopes)` fetches the token. The app needs its secret.

In a device authorization flow (OpenAPI 3.2) the program shows a code, the user types it on another device, and `device_wait` polls until they did, as above. It waits the interval that the server gives and 5 seconds more after each `slow_down`. A denied or expired code ends it with an error.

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

The setter accepts a token source in place of a token. The client asks the source before each request that needs the scheme, and the source gets the operation. `refreshing` returns one source, a `honig::Refreshing`: it renews the token before it expires, and concurrent requests share one renewal. The [recipe](recipe-oauth.md#refresh-the-token) shows it. A function or closure that takes `ops::Operation` and returns a future of the token is a [`TokenSource`](https://docs.rs/honig/latest/honig/trait.TokenSource.html), such as one token per operation. A type of your own implements `token` and returns its future boxed as a [`honig::Pending`](https://docs.rs/honig/latest/honig/type.Pending.html). Pass it as `honig::Credential::source(source)`. A source that matches on the operation stops compiling when an operation is renamed.

The webhook client asks its sources with `ops::WebhookOperation`.

Next: [retries and caching](client-retries.md).
