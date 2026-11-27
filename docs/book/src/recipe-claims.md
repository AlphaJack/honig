# Reuse an auth layer

You already run a JWT or session layer in front of the router. That layer puts its claims in the extensions of the request. Map the claims to the value of the scheme in its [`verify_` method](authentication.md):

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:claims}}
```
