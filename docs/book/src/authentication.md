# Authentication

Decide who sent each request and what it may do.

Honig finds the credential in the request and refuses a request without one. You say who the credential belongs to, in one `verify_` method per security scheme.

## Verify a credential

A scheme called `bearer` gives your `Api` the method `verify_bearer` and the associated type `Bearer`. The type is whatever your handlers want to know about the sender. The method returns that value for a valid credential and `None` for an invalid one.

This shop has several accounts. It stores the account of each token by the SHA-256 of the token:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:accounts}}
```

Here `Bearer` is the account, a `String`. The internal API declares the role `staff` on its scheme, so the method returns the account in an `api::Granted` with the roles of the token ([Scopes and roles](#check-scopes-and-roles)). `verify_bearer` looks up the digest of the token. An account has no role:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:credentials}}
```

The argument of the method depends on the scheme:

| Scheme | Argument |
|---|---|
| `apiKey`, `http bearer`, `oauth2`, `openIdConnect`, another `http` scheme | The key or token as `&str`. For an `apiKey` in a cookie it is the value of the cookie. |
| `http basic` | `api::Basic { user, password }`. |
| `mutualTLS` | None. See [Client certificates](#verify-a-client-certificate). |

## Read the credential in a handler

What your `verify_` method returned arrives in the handler as its `security` argument. Here `list_products` returns only the products of the account that sent the request:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:per-user}}
```

[Request handling](request-handling.md#what-a-handler-gets-in-its-security-argument) lists what the argument is for each shape of `security`.

### Two credentials at once

An operation can ask for two credentials together. This example is the public API of the honey shop, where visitors browse and shoppers buy.

<details>
<summary>The whole <code>public.yaml</code></summary>

```yaml
{{#include ../../../examples/shop/public.yaml:all}}
```

</details>

Its checkout needs the session cookie of the shopper and the CSRF token of that session in a header. A form of another site sends the cookie and never the header:

```yaml
{{#include ../../../examples/shop/public.yaml:checkout}}
```

The handler gets both values as `Security::SessionAndCsrf(shopper, csrf)` and checks that the header is the token of the session:

```rust
{{#include ../../../examples/shop/src/public.rs:checkout}}
```

```rust
{{#include ../../../examples/shop/src/public.rs:csrf}}
```

## Read credentials in a layer

An [operation layer](layers.md) runs after the server checked the credentials. It gets them in two forms:

| Call | Returns |
|---|---|
| `api::server::credentials(&req)` | What the request presented: one `Credential` variant per scheme, such as `Credential::Bearer("secret")`. A `match` on it stops compiling when the description adds a scheme. |
| `req.verified()` | What your `verify_` methods returned for the alternative that passed, as the generated `SchemeValue` enum. `req.security()` adds which alternative of the operation's `security` passed: an `honig::PassedSecurity`. |

[Limit the request rate](layers.md#limit-the-request-rate) uses the first form.

## Make a credential optional

An operation accepts both anonymous and signed-in requests when its `security` contains an empty alternative, such as `[{}, {session: []}]`. Every operation of the internal API needs its token, but anyone can browse the deals of the [public API](#two-credentials-at-once):

```yaml
{{#include ../../../examples/shop/public.yaml:deals}}
```

A session that your `Api` refuses gets `401`, so an invalid session never falls back to anonymous. The handler sees the difference in its `security` argument. Here a shopper who signed in gets a better deal:

```rust
{{#include ../../../examples/shop/src/public.rs:deals}}
```

An operation layer sees it too: `req.security()` is `None` for an anonymous request, and `req.verified()` is empty.

## Check scopes and roles

A scheme with scopes or roles has an enum of its own, such as `ops::AccountScope` for a scheme `account`. Its `verify_` method returns `api::Granted::new(value, scopes)` with the scopes that the credential grants, or `value.into()` for a credential that grants none.

When a scope is missing the server answers `403`. [`Granted`](https://docs.rs/honig/latest/honig/struct.Granted.html) explains the challenge that goes with it.

The internal API requires the role `staff` to add a product, as [Write the server](tutorial-server.md#verify-the-bearer-token) shows. The public API has scopes too. Its orders accept the session of the web shop, or a token of an app with `orders:read` or `orders:write`:

```yaml
{{#include ../../../examples/shop/public.yaml:orders}}
```

The shop stores the owner and the scopes of each token, by the SHA-256 of the token:

```rust
{{#include ../../../examples/shop/src/lib.rs:shop}}
```

`verify_account` looks up the digest of the token and returns both:

```rust
{{#include ../../../examples/shop/src/public.rs:scopes}}
```

## Use the request in `verify_`

A `verify_` method also receives the request, so it can use what a tower layer outside the server attached. See [Reuse an auth layer](recipe-claims.md).

`honig::peer(req.extensions())` returns the address of the client in the same way. Behind a reverse proxy see [Find the client behind a proxy](layers.md#find-the-client-behind-a-proxy).

## Verify a signature over the body

To verify a signature over the body, such as the one of a webhook, collect the body with `honig::read_body(&mut req).await` in a layer. The operation then decodes the same bytes. The signature is an HMAC-SHA256 over the message ID, the time and the body, sent in the headers `webhook-id`, `webhook-timestamp` and `webhook-signature`. A request older than five minutes is refused as a replay:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:signed-body}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:read-body}}
```

In a client, sign in the transport, where the request is final and includes the body. `sign` above is such a step. `reqwest-middleware` layers and tower layers can sign too.

## Verify a client certificate

With `mutualTLS` your TLS terminator verifies the certificate. The `verify_` method has no credential argument and inspects what the terminator reported, such as a header.

The internal API of the honey shop lets its warehouse report the stock with a certificate, as the scheme `warehouse`:

```yaml
{{#include ../../../examples/shop/internal.yaml:stock}}
```

```rust
{{#include ../../../examples/shop/src/internal.rs:verify-cert}}
```

> [!WARNING]
> Your terminator must remove those headers from every request that comes from outside. Otherwise a client sets them itself.

Next: [files and streams on the server](server-streams.md).
