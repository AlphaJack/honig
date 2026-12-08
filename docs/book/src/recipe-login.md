# Sign in with a session cookie

A browser signs in once and sends a session cookie with each later request. In this example a shopper creates an account, signs in, checks out with the cookie and its CSRF token, and signs out. A browser would keep the cookie. Here the program does.

## Run it

```console
$ cargo run --package shop --example login
account:  ann@example.com has the id 0
cookie:   session, Max-Age=86400, Path=/, HttpOnly, Secure, SameSite=Lax
order:    2 jars for 17.80 euros
cleared:  true
again:    refused
```

## The program

```rust
{{#include ../../../examples/shop/examples/login.rs}}
```

## The flow

```mermaid
sequenceDiagram
    participant browser as Browser
    participant shop as Shop
    browser->>shop: signIn with email and password
    shop-->>browser: 204 with Set-Cookie: session=... and X-CSRF-Token
    browser->>shop: checkout with Cookie: session=... and X-CSRF-Token
    shop-->>browser: 201 Created
    browser->>shop: signOut with Cookie: session=... and X-CSRF-Token
    shop-->>browser: 204 with Set-Cookie: session=, Max-Age=0
```

## Describe it

Declare the `Set-Cookie` header, and the generated response has a field for it:

```yaml
{{#include ../../../examples/shop/public.yaml:sign-in}}
```

The session itself is a security scheme, an API key in a cookie:

```yaml
{{#include ../../../examples/shop/public.yaml:session}}
```

## Sign in

```rust
{{#include ../../../examples/shop/src/public.rs:sign-in}}
```

```rust
{{#include ../../../examples/shop/src/public.rs:session-token}}
```

The field is an `api::SetCookie`: each cookie goes out on a header line of its own, because an `Expires` date contains a comma. A browser stores the cookie and hides `Set-Cookie` from the page, so a client in a browser reads the header as hidden (`is_hidden()`), not as missing.

## Use the session

Honig finds the cookie in each request and asks you who it belongs to:

```rust
{{#include ../../../examples/shop/src/public.rs:verify-session}}
```

An operation with `session` in its `security` gets the shopper in its `security` argument, as the [checkout](authentication.md#read-the-credential-in-a-handler) does.

## Sign out

```rust
{{#include ../../../examples/shop/src/public.rs:sign-out}}
```

## On the client

A browser sends the cookie by itself. With `with_session_from_transport()` the generated client sends no `Cookie` header of its own. [Run the client in the browser](recipe-browser.md) shows the client, and [Cookie sessions](client.md#create-a-client) explains the method.

Next: [sign in with OAuth2](recipe-oauth.md).
