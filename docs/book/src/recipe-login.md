# Sign in with a session cookie

A shopper with an [account](recipe-signup.md) signs in, and the browser remembers them with a cookie.

```mermaid
sequenceDiagram
    participant browser as Browser
    participant shop as Storefront
    browser->>shop: signIn with email and password
    shop-->>browser: 204 with Set-Cookie: session=...
    browser->>shop: checkout with Cookie: session=...
    shop-->>browser: 201 Created
    browser->>shop: signOut with Cookie: session=...
    shop-->>browser: 204 with Set-Cookie: session=, Max-Age=0
```

## Describe it

Declare the `Set-Cookie` header, and the generated response has a field for it:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:sign-in}}
```

The session itself is a security scheme, an API key in a cookie:

```yaml
session:
  type: apiKey
  in: cookie
  name: session
```

## Sign in

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:sign-in}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:session-token}}
```

The field is an `api::SetCookie`: each cookie goes out on a header line of its own, because an `Expires` date contains a comma. A browser stores the cookie and hides `Set-Cookie` from the page, so a client in a browser reads the header as hidden (`is_hidden()`), not as missing.

## Use the session

Honig finds the cookie in each request and asks you who it belongs to:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:verify-session}}
```

An operation with `session` in its `security` gets the shopper in its `security` argument, as the [checkout](authentication.md#two-credentials-at-once) does.

## Sign out

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:sign-out}}
```

## On the client

A browser sends the cookie by itself. With `honig::CookieJar` the generated client sends no `Cookie` header of its own:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:cookie-jar}}
```

See [Cookie sessions](client.md#cookie-sessions).
