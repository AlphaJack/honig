# Reuse an auth layer

Do you already run an auth layer in front of your router, such as one that verifies a JWT or a session? Keep it. You don't have to verify anything twice.

Such a layer puts its claims in the extensions of each request that it accepts:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:claims}}
```

In your [`verify_` method](authentication.md), return those claims as the value of the scheme. The method doesn't check the credential again:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:claims-verify}}
```

Your handlers then get the claims in their `security` argument, like any other verified sender.

The request still needs the credential that the description declares. Without it the server answers `401` before the method runs.

Add your auth layer outside the server, as in [Order a middleware stack](recipe-stack.md).
