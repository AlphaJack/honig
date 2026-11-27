# Map the errors of outer layers

A layer outside the server answers in its own format. Its answers go out in the error schema of the description when they pass through `errors()`. [Layers](layers.md#add-layers-outside-the-server) shows a fallback that does this.

Some layers fail with an error and write no answer, such as a timeout or a full queue. Send their errors through the `HandleErrorLayer` of axum:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:outer-errors}}
```
