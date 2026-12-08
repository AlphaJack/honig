# Authentication

Honig finds the credential in the request and refuses a request without one. You say who the credential belongs to, in one `verify_` method per security scheme. In this example we send the public API of the shop requests with and without a session, its CSRF token and the tokens of apps. Then the warehouse reports the stock to the internal API with its client certificate.

## Run it

```console
$ cargo run -p shop --example auth
visitor:   200 [{"name":"Chestnut honey","price":"7.50","percentOff":10}]
ann:       200 [{"name":"Chestnut honey","price":"7.50","percentOff":15}]
forged:    401 {"type":"about:blank","title":"Unauthorized","status":401}
cookie:    401 {"type":"about:blank","title":"Unauthorized","status":401}
other:     403 {"message":"the CSRF token is not the one of the session"}
both:      201 {"id":0,"status":"paid","jars":2,"total":"17.80"}
read:      200 [{"id":0,"status":"paid","jars":2,"total":"17.80"}]
none:      403 {"type":"about:blank","title":"Forbidden","status":403,"detail":"the credentials lack some required scopes: `orders:read`"}
success:   204
failed:    401 {"message":"Unauthorized"}
```

## The program

```rust
{{#include ../../../examples/shop/examples/auth.rs}}
```

## Verify a credential

A scheme called `account` gives your `Api` the method `verify_account` and the associated type `Account`. The type is whatever your handlers want to know about the sender. The method returns that value for a valid credential and `None` for an invalid one, which the server answers with `401`. The shop stores the owner and the scopes of each token by the SHA-256 of the token:

```rust
{{#include ../../../examples/shop/src/public.rs:scopes}}
```

The argument of the method depends on the scheme:

| Scheme | Argument |
|---|---|
| `apiKey`, `http bearer`, `oauth2`, `openIdConnect`, another `http` scheme | The key or token as `&str`. For an `apiKey` in a cookie it is the value of the cookie. |
| `http basic` | `api::Basic { user, password }`. |
| `mutualTLS` | None. See [Verify a client certificate](#verify-a-client-certificate). |

A `verify_` method also receives the request, so it can use what a tower layer outside the server attached, such as the claims of a JWT that it verified, or `honig::peer(req.extensions())`, the address of the client.

## Check scopes and roles

A scheme with scopes or roles has an enum of its own, such as `ops::AccountScope`. Its `verify_` method returns `api::Granted::new(value, scopes)` with the scopes that the credential grants, or `value.into()` for a credential that grants none. When a scope is missing the server answers `403`, as it does for the token `none`. [`Granted`](https://docs.rs/honig/latest/honig/struct.Granted.html) explains the challenge that goes with it.

## Read the credential in a handler

What your `verify_` methods returned arrives in the handler as `req.security`. The checkout asks for two credentials together, the session cookie and the CSRF token of that session in a header: a form of another site sends the cookie and never the header. The handler gets both as `Security::CsrfAndSession(csrf, shopper)` and checks that the header is the token of the session:

```rust
{{#include ../../../examples/shop/src/public.rs:checkout}}
```

```rust
{{#include ../../../examples/shop/src/public.rs:csrf}}
```

[Request handling](request-handling.md#what-a-handler-gets-in-its-security-argument) lists what `req.security` is for each shape of `security`.

## Make a credential optional

An operation accepts both anonymous and signed-in requests when its `security` contains an empty alternative, such as `[{}, {session: []}]`. The deals do. A session that your `Api` refuses gets `401`, so an invalid session never falls back to anonymous:

```rust
{{#include ../../../examples/shop/src/public.rs:deals}}
```

## Read credentials in a layer

An [operation layer](layers.md) runs after the server checked the credentials. It gets them in two forms:

| Call | Returns |
|---|---|
| `api::server::credentials(&req)` | What the request presented: one `Credential` variant per scheme, such as `Credential::Bearer("secret")`. A `match` on it stops compiling when the description adds a scheme. |
| `req.verified()` | What your `verify_` methods returned for the alternative that passed, as the generated `SchemeValue` enum. `req.security()` adds which alternative of the operation's `security` passed: an `honig::PassedSecurity`. Both are empty for an anonymous request. |

## Verify a signature over the body

To verify a signature over the body, such as the one of a webhook, collect the body with `honig::read_body(&mut req).await` in an operation layer, such as `tower::filter::AsyncFilterLayer::new(verify)`. The operation then decodes the same bytes. This signature is an HMAC-SHA256 over the message ID, the time and the body, sent in the headers `webhook-id`, `webhook-timestamp` and `webhook-signature`. A request older than five minutes is refused as a replay:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/layers.rs:signed-body}}
```

In a client, sign in the transport, where the request is final and includes the body. `sign` above is such a step.

## Verify a client certificate

With `mutualTLS` your TLS terminator verifies the certificate. The `verify_` method has no credential argument and inspects what the terminator reported, such as a header:

```rust
{{#include ../../../examples/shop/src/internal.rs:verify-cert}}
```

> [!WARNING]
> Your terminator must remove those headers from every request that comes from outside. Otherwise a client sets them itself.

Next: [files and streams on the server](streams.md).
