# Authentication

Honig finds the credential in the request and refuses a request without one. You say who the credential belongs to, in one `verify_` method per security scheme.

## Verify a credential

A scheme called `apiKey` gives your `Api` the method `verify_api_key` and the associated type `ApiKey`. The type is whatever your handlers want to know about the sender. The method returns that value for a valid credential and `None` for an invalid one.

This shop has several sellers. It stores the seller of each API key by the SHA-256 of the key:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:sellers}}
```

Here `ApiKey` is the seller, a `String`. The catalog declares the role `staff` on its scheme, so the method returns the seller in an `api::Granted` with the roles of the key ([Scopes and roles](#scopes-and-roles)). `verify_api_key` looks up the digest of the key. A seller has no role:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:credentials}}
```

The argument of the method depends on the scheme:

| Scheme | Argument |
|---|---|
| `apiKey`, `http bearer`, `oauth2`, `openIdConnect`, another `http` scheme | The key or token as `&str`. For an `apiKey` in a cookie it is the value of the cookie. |
| `http basic` | `api::Basic { user, password }`. |
| `mutualTLS` | None. See [Client certificates](#client-certificates). |

## What a handler receives

What your `verify_` method returned arrives in the handler as its `security` argument. Here `list_products` returns only the products of the seller who sent the request:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:per-user}}
```

[Request handling](request-handling.md#what-a-handler-gets-in-its-security-argument) lists what the argument is for each shape of `security`.

### Two credentials at once

An operation can ask for two credentials together. The catalog has one scheme, so this example is the second API of the honey shop: its storefront, where visitors browse and shoppers buy.

<details>
<summary>The whole <code>storefront.yaml</code></summary>

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:all}}
```

</details>

Its checkout needs the key of the app and the session of the shopper:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:checkout}}
```

The handler gets both values as `Security::AppAndSession(app, shopper)` and compares their accounts:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:checkout}}
```

## Credentials in a layer

An [operation layer](layers.md) runs after the server checked the credentials. It gets them in two forms:

| Call | Returns |
|---|---|
| `api::server::credentials(&req)` | What the request presented: one `Credential` variant per scheme, such as `Credential::ApiKey("secret")`. A `match` on it stops compiling when the description adds a scheme. |
| `req.extensions().get::<api::Passed<api::server::SchemeValue<Catalog>>>()` | What your `verify_` methods returned for the alternative that passed. `SchemeValue` is the generated enum of those values, and `Catalog` is your type that implements `Api`. |

[Limit anonymous requests](recipe-anonymous.md) uses the second form.

## Scopes and roles

A scheme with scopes or roles has an enum of its own, such as `ops::AccountScope` for a scheme `account`. Its `verify_` method returns `api::Granted { value, scopes }` with the scopes that the credential grants.

The server compares the granted scopes with the requirement of the operation. When a scope is missing it answers `403`. For a bearer token the answer also has `WWW-Authenticate: Bearer error="insufficient_scope", scope="orders:write"`, which RFC 6750 defines. Other schemes get no challenge.

The catalog requires the role `staff` to add a product, as [Write the server](tutorial-server.md#verify-the-api-key) shows. The storefront has scopes too. Its orders need a token of an account with `orders:read` or `orders:write`:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:orders}}
```

The storefront stores the owner and the scopes of each token, by the SHA-256 of the token:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:accounts}}
```

`verify_account` looks up the digest of the token and returns both:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:scopes}}
```

## Use the request in `verify_`

A `verify_` method also receives the request, so it can use what a tower layer outside the server attached. See [Reuse an auth layer](recipe-claims.md).

`honig::peer(req.extensions())` returns the address of the client in the same way. Behind a reverse proxy see [Find the client behind a proxy](recipe-proxy.md).

## Verify a signature over the body

To verify a signature over the body, such as the one of a webhook, collect the body with `honig::read_body(&mut req).await` in a layer. The operation then decodes the same bytes:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:signed-body}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:read-body}}
```

The length of the body stands in for a real HMAC here, to keep the example short.

In a client, sign in the transport, where the request is final and includes the body. `reqwest-middleware` layers and tower layers can sign too.

## Client certificates

With `mutualTLS` your TLS terminator verifies the certificate. The `verify_` method has no credential argument and inspects what the terminator reported, such as a header.

The back office of the honey shop lets its warehouse report the stock with a certificate, as the scheme `warehouse`:

```yaml
{{#include ../../../tests/fixtures/v32/backoffice.yaml:stock}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_backoffice/main.rs:verify-cert}}
```

> [!WARNING]
> Your terminator must remove those headers from every request that comes from outside. Otherwise a client sets them itself.
