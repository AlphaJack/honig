# Sign in with OAuth2

A shopper signs in on a page of the authorization server, and your app gets a token with the permissions that the shopper granted. This recipe is the authorization code flow with PKCE, from the side of the client. It needs the `oauth` and `pkce` features of Honig.

```mermaid
sequenceDiagram
    participant app as Your app
    participant auth as Authorization server
    participant shop as Storefront
    app->>auth: 1. Send the shopper to the authorization URL
    auth-->>app: The shopper comes back with a code
    app->>auth: 2. Exchange the code and the PKCE verifier
    auth-->>app: A token
    app->>shop: listOrders with the token
    shop-->>app: The orders
```

## Describe it

The [storefront](authentication.md#two-credentials-at-once) of the honey shop declares the flow on its scheme `account`:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:oauth}}
```

The module `api::oauth::account` gets one function per step.

## Step 1: send the shopper to the authorization server

Create the pair with `honig::Pkce::new()`. Keep it and your `state` until step 2.

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/oauth.rs:url}}
```

## Step 2: exchange the code

The shopper comes back to your redirect URI with a `code` and your `state`. Check the `state`, then exchange the code:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/oauth.rs:code}}
```

`exchange_code` returns the token and changes no client. The client that `sign_in` returns sends it, also from an `Arc` that many tasks share.

## Refresh the token

`honig::Refreshing` stores the token and renews it once `expires_in` has passed. Requests that need the token meanwhile wait for one renewal and send the new token:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/oauth.rs:refresh}}
```

## On the server

A token is a credential like any other: `verify_account` says who it belongs to and which scopes it grants. See [Scopes and roles](authentication.md#scopes-and-roles). [OAuth2](client-oauth.md) lists the functions of the other flows.
