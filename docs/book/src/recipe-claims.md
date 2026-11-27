# Reuse an auth layer

You already run a JWT or session layer in front of the router. That layer puts its claims in the extensions of the request. The [`verify_` method](authentication.md) of the scheme maps the claims to the value of its scheme:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:claims}}
```
