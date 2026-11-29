# Keep your own types apart

The generated types follow the description. A change to the description changes them. Keep the types of your storage and your business logic apart, and convert at the edge of each handler. A change of the API then touches the conversions and nothing else.

A row of the database has plain columns. Two functions convert between the row and the product of the API:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:storage}}
```

The conversion into the API parses, because `sku` is a [checked type](types-checked.md). A stored SKU that the `pattern` refuses is an `api::BuildError`. `?` in a handler answers `500` for it, because the invalid value came from the data of the server itself.

The other direction cannot fail. A checked value is always valid text.
