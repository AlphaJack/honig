# Check who sent a request

Honig finds the credential in the request and rejects a request without one. You say who the credential belongs to, in one `verify_` method per security scheme. In this example we send the shop's public API requests with and without a session, its CSRF token and app tokens. Then the warehouse reports the stock to the internal API with its client certificate.

## Run it

```console
{{#include generated/run/auth.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/auth.rs}}
```

`request` and `shown` come from the shop's [`demo`](server.md#the-program) module.

## Verify a credential

A scheme called `account` gives your `Api` the method `verify_account` and the associated type `Account`. The type is whatever your handlers want to know about the sender. The method returns that value for a valid credential and `None` for an invalid one, which the server answers with `401`. The shop stores each token's owner and scopes by the token's SHA-256:

```rust
{{#include ../../../examples/shop/src/public.rs:scopes}}
```

The method's argument depends on the scheme:

| Scheme | Credential argument |
|---|---|
| `apiKey`, `http bearer`, `oauth2`, `openIdConnect`, another `http` scheme | The key or token as `&str`; for an `apiKey` in a cookie it is the value of the cookie |
| `http basic` | `api::Basic { user, password }` |
| `mutualTLS` | None; see [Verify a client certificate](#verify-a-client-certificate) |

A `verify_` method also receives the request, so it can use what a tower layer outside the server attached, such as the claims of a JWT that it verified, or the client's address that a [layer](layers.md#find-the-client-behind-a-proxy) found.

## Check scopes and roles

A scheme with scopes or roles has its own enum, such as `ops::AccountScope`. Its `verify_` method returns an `api::Granted` of the value and the scopes that the credential grants, built with `Granted::new`, or `value.into()` for a credential that grants none. When a scope is missing the server answers `403`, as it does for the app without `orders:read`. [`Granted`](https://docs.rs/honig/latest/honig/struct.Granted.html) explains the challenge that goes with it.

## Read the credential in a handler

What your `verify_` methods returned arrives in the handler as `req.security`. The checkout asks for two credentials together, the session cookie and that session's CSRF token in a header: a form on another site sends the cookie and never the header. The handler gets both as the fields `csrf` and `session` of `Security` and checks that the header is the session's token:

```rust
{{#include ../../../examples/shop/src/public.rs:checkout}}
```

```rust
{{#include ../../../examples/shop/src/public.rs:csrf}}
```

[Request handling](request-handling.md#what-a-handler-gets-in-its-security-argument) lists what `req.security` is for each shape of `security`.

## Make a credential optional

An operation accepts both anonymous and signed-in requests when its `security` contains an empty alternative, such as `[{}, {session: []}]`. The deals do. A session that your `Api` rejects gets `401`, so an invalid session never falls back to anonymous:

```rust
{{#include ../../../examples/shop/src/public.rs:deals}}
```

## Read credentials in a layer

An [operation layer](layers.md) runs after the server checked the credentials, so it can read them. `api::server::credentials(&req)` returns what the request presented, one `Credential` per scheme, such as `Credential::Bearer("secret")`: the shop's rate limit counts each sender by it. `req.verified()` returns what your `verify_` methods returned, as the generated `SchemeValue` enum, and `req.security()` which alternative of the operation's `security` passed, as an `honig::SecurityRequirement`. An anonymous request has neither. A layer for any API, which does not know the generated types, gets the credentials with `req.presented()`: one `honig::Presented` per scheme, whose `Debug` hides the secrets.

## Verify a signed request

To verify a signed request, such as a webhook, collect the body with `honig::read_body(&mut req).await` in an operation layer, such as `tower::filter::AsyncFilterLayer::new(move |req| verify(key, req))`. The operation then decodes the same bytes. This signature is an HMAC-SHA256 over the message ID, the time and the body under the key of the receiver, sent in the headers `webhook-id`, `webhook-timestamp` and `webhook-signature`. The shop derives that key from its own key and the receiver's origin, so a callback signed for one receiver fails at every other. A request older than `TOLERANCE` or with an ID that was accepted before is rejected as a replay:

```rust
{{#include ../../../examples/shop/src/webhooks.rs:signed-body}}
```

In a client, sign in the transport, where the request is final and includes the body. `sign` above is such a step.

## Verify a client certificate

With `mutualTLS` your TLS terminator verifies the certificate. The `verify_` method has no credential argument and inspects what the terminator reported in headers, beside the terminator's secret:

```rust
{{#include ../../../examples/shop/src/internal.rs:verify-cert}}
```

[Behind a proxy](deploy.md#client-certificates-through-the-proxy) says why the secret matters and what the terminator must remove.

Next: [files and streams on the server](streams.md).
