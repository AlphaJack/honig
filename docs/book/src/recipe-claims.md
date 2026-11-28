# Reuse an auth layer

You already run an auth layer in front of the router, such as one that verifies a JWT or a session. That layer puts its claims in the extensions of each request that it accepts:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:claims}}
```

Return the claims as the value of the scheme in its [`verify_` method](authentication.md). The method does not check the credential again:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/auth.rs:claims-verify}}
```

The request still needs the credential that the description declares. Without it the server answers `401` before the method runs.

Add the layer outside the server, as in [Order a middleware stack](recipe-stack.md).
