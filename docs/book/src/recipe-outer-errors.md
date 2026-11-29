# Map the errors of outer layers

Your API promises one error format. A layer outside the server doesn't know that and answers in its own. Let's fix that.

There are two cases. A layer that writes its own answer can pass it through `errors()`. [Layers](layers.md#add-layers-outside-the-server) shows a fallback that does this.

The second case is a layer that fails with an error and writes no answer, such as a timeout or a full queue. Send those errors through the `HandleErrorLayer` of axum, and build the answer with `errors()` there:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:outer-errors}}
```

Now a client decodes a timeout as the same typed error as any other refusal.
