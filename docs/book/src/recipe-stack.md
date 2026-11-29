# Order a middleware stack

Which layer runs first? With layers inside and outside the server, that's easy to get wrong. This stack has both kinds, written in the order in which a request passes them:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:stack}}
```

Read it top to bottom, with one exception that the comment points out: of the layers outside, the last one added runs first.

[Layers](layers.md#choose-where-a-layer-goes) explains which layers go inside and which go outside.
