# Authentication

Write one `verify_` method per security scheme that the operations use. The server calls it with the credential of the request. Your method says who sent the request.

## Verify a credential

A scheme `apiKey` gives your `Api` the method `verify_api_key` and the associated type `ApiKey`. The method returns an `ApiKey` for a valid credential and `None` for an invalid credential.

This shop has several sellers. It stores the seller of each API key by the SHA-256 of the key, so it stores no key and the duration of a lookup tells nothing about one:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:sellers}}
```

`ApiKey` is the seller, a `String`. `verify_api_key` looks the digest of the key up:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:credentials}}
```

The argument depends on the scheme:

| Scheme | Argument |
|---|---|
| `apiKey`, `http bearer`, `oauth2`, `openIdConnect`, another `http` scheme | The key or token as `&str`. For an `apiKey` in a cookie it is the value of the cookie. |
| `http basic` | `api::Basic { user, password }`. |
| `mutualTLS` | None. See [Client certificates](#client-certificates). |

## What a handler receives

A handler gets the value of `verify_` in `ctx.security`. Here `list_products` returns only the products of the seller who sent the request:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:per-user}}
```

{{#include generated/verified.md:5:}}

The catalog of the tutorial has one scheme, an API key. The next example is another API, a checkout. It needs two credentials: the key of the app and the session of the shopper. The handler gets `Security::KeyAndSession(app, shopper)`, both values, and compares their accounts:

```yaml
{{#include ../../../tests/fixtures/v32/security.yaml:checkout}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_security.rs:checkout}}
{{#include ../../../tests/e2e/tests/v32_security.rs:checkout-end}}
```

## Credentials in a layer

An [operation layer](layers.md) runs after the server checked the credentials. It gets them through the request in two forms:

| Call | Returns |
|---|---|
| `api::server::credentials(&req)` | What the request presented: one `Credential` variant per scheme, such as `Credential::ApiKey("secret")`. A `match` on it stops compiling when the description adds a scheme. |
| `req.extensions().get::<api::Passed<api::server::SchemeValue<Catalog>>>()` | What your `verify_` methods returned for the alternative that passed. `SchemeValue` is the generated enum of those values, and `Catalog` is your type that implements `Api`. |

[Limit anonymous requests](recipe-anonymous.md) uses the second form.

## The `WWW-Authenticate` header

Every `401` of an operation contains `WWW-Authenticate` with a challenge for its `http` schemes (`Bearer`, `Basic`). This includes a `401` that your handler returns.

An `apiKey` or `mutualTLS` scheme has no HTTP authentication scheme for a challenge (RFC 9110 section 11.6.1). A `401` for such a scheme has no `WWW-Authenticate`.

## Scopes and roles

A scheme with scopes or roles has an enum of its own, such as `ops::PatScope` for a scheme `pat`. Its `verify_` method returns `api::Granted { value, scopes }` with the scopes that the credential grants.

The server compares the granted scopes with the requirement of the operation. When a scope is missing it answers `403` with `WWW-Authenticate: Bearer error="insufficient_scope", scope="orders:write"`. The header lists the scopes that the operation requires. The message lists the missing ones.

Each scheme has its own enum. So a token of one scheme cannot grant a scope of another scheme.

The catalog has no scopes. This example is another API, for orders. Its operations need a token with `orders:read` or `orders:write`:

```yaml
{{#include ../../../tests/fixtures/v32/scopes.yaml:scopes}}
```

Its server stores the owner and the scopes of each token, by the SHA-256 of the token:

```rust
{{#include ../../../tests/e2e/tests/v32_scopes.rs:tokens}}
```

`verify_pat` looks the digest of the token up and returns both:

```rust
{{#include ../../../tests/e2e/tests/v32_scopes.rs:scopes}}
```

## Use the request in `verify_`

A `verify_` method also receives the request. It can use a value that a tower layer outside the server attached, such as the claims of an auth layer that you already run. [Reuse an auth layer](recipe-claims.md) shows it.

`honig::peer(req.extensions())` returns the address of the client in the same way. Behind a reverse proxy see [Find the client behind a proxy](recipe-proxy.md).

## Verify a signature over the body

Some schemes sign the body. An example is a webhook with a signature of its body in a header. Collect the body with `honig::read_body(&mut req).await` in the layer that verifies the signature. The operation then decodes the same bytes and collects nothing again:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:signed-body}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:read-body}}
```

A layer that does not call `read_body` runs before the body is consumed. So a refused request never consumes its body.

In a client, sign in the transport, where the request is final and includes the body. `reqwest-middleware` layers and tower layers can sign too.

## Client certificates

A `mutualTLS` scheme passes only when its `verify_` method returns `Some`. The method has no credential argument. It inspects what your TLS terminator verified, such as a header that the terminator sets or an extension that a layer outside the server adds.

The catalog has no such scheme, so this example is another API with a scheme `cert`:

```rust
{{#include ../../../tests/e2e/tests/v32_mtls.rs:verify-cert}}
```

The terminator must remove those headers from every request that comes from outside. Otherwise a client sets them itself.
