# Authentication

Authentication with Honig has a clear split of work. Honig finds the credential in the request and refuses a request without one. You answer a single question: who does this credential belong to?

You answer it in one `verify_` method per security scheme of your description.

## Verify a credential

A scheme called `apiKey` gives your `Api` the method `verify_api_key` and the associated type `ApiKey`. The type is yours to choose: whatever your handlers want to know about the sender. The method returns that value for a valid credential and `None` for an invalid one.

Let's look at a shop with several sellers. It stores the seller of each API key by the SHA-256 of the key. So it stores no key at all, and the duration of a lookup tells an attacker nothing:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:sellers}}
```

Here `ApiKey` is the seller, a `String`. `verify_api_key` looks up the digest of the key:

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

Whatever your `verify_` method returned arrives in the handler as `ctx.security`. Here `list_products` returns only the products of the seller who sent the request:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:per-user}}
```

No header parsing and no lookup in the handler. It gets the seller, already verified.

{{#include generated/verified.md:5:}}

### Two credentials at once

An operation can ask for two credentials together. The catalog of the tutorial has one scheme, so let's look at the second API of the honey shop: its storefront, where visitors browse and shoppers buy.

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

An [operation layer](layers.md) runs after the server checked the credentials. So a layer can ask who is calling, in two forms:

| Call | Returns |
|---|---|
| `api::server::credentials(&req)` | What the request presented: one `Credential` variant per scheme, such as `Credential::ApiKey("secret")`. A `match` on it stops compiling when the description adds a scheme. |
| `req.extensions().get::<api::Passed<api::server::SchemeValue<Catalog>>>()` | What your `verify_` methods returned for the alternative that passed. `SchemeValue` is the generated enum of those values, and `Catalog` is your type that implements `Api`. |

[Limit anonymous requests](recipe-anonymous.md) uses the second form.

## The `WWW-Authenticate` header

You don't write this header. Every `401` of an operation contains `WWW-Authenticate` with a challenge for its `http` schemes (`Bearer`, `Basic`). That includes a `401` that your handler returns.

An `apiKey` or `mutualTLS` scheme has no HTTP authentication scheme for a challenge. A `401` for such a scheme has no `WWW-Authenticate`.

## Scopes and roles

Does a scheme have scopes or roles? Then you say which ones a credential grants, and Honig checks them against each operation.

A scheme with scopes has an enum of its own, such as `ops::AccountScope` for a scheme `account`. Its `verify_` method returns `api::Granted { value, scopes }` with the scopes that the credential grants.

The server compares the granted scopes with the requirement of the operation. When a scope is missing it answers `403` with `WWW-Authenticate: Bearer error="insufficient_scope", scope="orders:write"`. So a handler runs only for a sender who may call it.

The catalog has no scopes, but the storefront does. Its orders need a token of an account with `orders:read` or `orders:write`:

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

Each scheme has its own enum. So a token of one scheme can't grant a scope of another scheme.

## Use the request in `verify_`

A `verify_` method also receives the request. That's useful when a tower layer outside the server already did the work, such as an auth layer that you run today: the method can use the claims that the layer attached. [Reuse an auth layer](recipe-claims.md) shows how.

`honig::peer(req.extensions())` returns the address of the client in the same way. Behind a reverse proxy see [Find the client behind a proxy](recipe-proxy.md).

## Verify a signature over the body

Some schemes sign the body. A webhook with a signature of its body in a header is the usual example. To check it you need the bytes of the body before the handler runs.

Collect them with `honig::read_body(&mut req).await` in the layer that verifies the signature. The operation then decodes the same bytes, and nothing is collected twice:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:signed-body}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:read-body}}
```

The length of the body stands in for a real HMAC here, to keep the example short.

In a client, sign in the transport, where the request is final and includes the body. `reqwest-middleware` layers and tower layers can sign too.

## Client certificates

With `mutualTLS` the credential is a certificate, and your TLS terminator verifies it before the request reaches you. So the `verify_` method has no credential argument. It inspects what the terminator reported, such as a header that the terminator sets.

The catalog has no such scheme, so this example is another API with a scheme `cert`:

```rust
{{#include ../../../tests/e2e/tests/v32_mtls.rs:verify-cert}}
```

> [!WARNING]
> Your terminator must remove those headers from every request that comes from outside. Otherwise a client sets them itself and walks right in.
