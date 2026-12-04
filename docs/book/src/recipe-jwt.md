# Verify a JWT

Use this when an identity provider signs in your staff and hands them a JWT. The [tutorial](tutorial-server.md#verify-the-bearer-token) compares the bearer token with a fixed one. Here `verify_bearer` checks a JWT instead: its signature, its expiry, its issuer and its audience.

The example uses the [`jsonwebtoken`](https://docs.rs/jsonwebtoken) crate with tokens signed with Ed25519:

```toml
{{#include ../../../tests/e2e/Cargo.toml:jsonwebtoken}}
```

Load the public keys of the provider at startup from its JWK set, by their `kid`. The provider can then add a key and sign with it, and you don't deploy:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/jwt.rs:keys}}
```

Declare the claims that you read. The member of the staff is the `sub`, and the scopes come in `scope`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/jwt.rs:claims}}
```

In your [`verify_` method](authentication.md), pick the key by the token's `kid` and decode the token. `decode` checks the signature and `exp`, and `Validation` adds the issuer and the audience. Return the member of the staff as the value of the scheme, and the scopes as its scopes:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/jwt.rs:verify}}
```

A token that fails any check gets `401`. The server checks the scopes of each operation itself: a token without `staff` gets `403` from `createProduct`. A scope that the description does not declare is left out, since the provider may issue scopes for other APIs.

Your handlers get the `StaffId` in their `security` argument.

Next: [send and receive a callback](recipe-callbacks.md).
