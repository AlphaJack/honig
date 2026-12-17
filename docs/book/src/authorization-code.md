# Sign in with OAuth2

Use this when your app acts for a shopper and must not see the shopper's password.

A shopper signs in on a page of the authorization server, and your app gets a token with the permissions that the shopper granted. This example is the authorization code flow with PKCE, from the side of the client. It needs the `pkce` feature of Honig.

```mermaid
sequenceDiagram
    participant app as Your app
    participant auth as Authorization server
    participant shop as Shop
    app->>auth: 1. Send the shopper to the authorization URL
    auth-->>app: The shopper comes back with a code
    app->>auth: 2. Exchange the code and the PKCE verifier
    auth-->>app: A token
    app->>shop: listOrders with the token
    shop-->>app: The orders
```

## Run it

The shop runs in memory, and its public API is the authorization server too. The program signs ann in for the web shop and lists the orders of ann:

```console
{{#include generated/run/authorization_code.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/authorization_code.rs}}
```

## Describe it

The [public API](authentication.md#read-the-credential-in-a-handler) of the honey shop declares the flow on its scheme `account`:

```yaml
{{#include ../../../examples/shop/public.yaml:oauth}}
```

The module `api::oauth::account` gets one function per step.

## Step 1: send the shopper to the authorization server

Create the pair with `honig::Pkce::new()`. It fails with `honig::NoRandomness` only when the OS gives no randomness. Keep it and a random `state` until step 2. `authorization_url` returns the page to send the shopper to.

## Step 2: exchange the code

The shopper comes back to your redirect URI with a `code` and your `state`. Check the `state`, then exchange the code with `exchange_code`. It returns the token and changes no client. The client that receives it sends it, also from an `Arc` that many tasks share. A code is accepted once.

## Refresh the token

The program passes the token through `refreshing`, which renews it before `expires_in` ends. [Refresh a token that expires](client-oauth.md#refresh-a-token-that-expires) explains how.

## On the server

A token is a credential like any other: `verify_account` says who it belongs to and which scopes it grants. The shop stores when each one ends, as its `expires_in` says: a token after an hour, a code after a minute, a device code after ten minutes, a refresh token after 30 days. The token endpoint accepts a code or a refresh token once, a failed exchange included, and replaces a refresh token with a new one. [OAuth2](client-oauth.md) lists the functions of the other flows.

Next: [send and receive a callback](callbacks.md).
