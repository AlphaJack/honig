# Order a middleware stack

This stack has layers outside the server and layers inside it. They appear in the order in which a request passes them:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:stack}}
```

[Layers](layers.md#choose-where-a-layer-goes) explains which layers go inside and which go outside.
