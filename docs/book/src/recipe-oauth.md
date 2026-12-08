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

## Describe it

The [public API](authentication.md#read-the-credential-in-a-handler) of the honey shop declares the flow on its scheme `account`:

```yaml
{{#include ../../../examples/shop/public.yaml:oauth}}
```

The module `api::oauth::account` gets one function per step.

## Run it

The shop runs in memory, and its public API is the authorization server too. The program signs ann in for the web shop and lists the orders of ann:

```console
$ cargo run --package shop --example authorization_code
open:     https://shop.example.com/api/v1/oauth/authorize
back:     with a code and the state of this sign-in
token:    for 3600 s, with a refresh token
orders:   0 for ann
again:    refused
```

## Step 1: send the shopper to the authorization server

Create the pair with `honig::Pkce::new()`. It fails with `honig::NoRandomness` only when the OS gives no randomness. Keep it and a random `state` until step 2. `authorization_url` returns the page to send the shopper to.

## Step 2: exchange the code

The shopper comes back to your redirect URI with a `code` and your `state`. Check the `state`, then exchange the code with `exchange_code`. It returns the token and changes no client. The client that receives it sends it, also from an `Arc` that many tasks share. A code is accepted once.

## Refresh the token

`refreshing` returns a `honig::Refreshing` that stores the token and renews it with its refresh token before `expires_in` ends. Requests that need the token meanwhile wait for one renewal and send the new token.

## On the server

A token is a credential like any other: `verify_account` says who it belongs to and which scopes it grants. See [Scopes and roles](authentication.md#check-scopes-and-roles). [OAuth2](client-oauth.md) lists the functions of the other flows.

## The program

```rust
{{#include ../../../examples/shop/examples/authorization_code.rs}}
```

Next: [send and receive a callback](recipe-callbacks.md).
