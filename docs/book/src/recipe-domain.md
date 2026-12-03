# Keep your own types apart

Use this when your storage or business logic must not change each time the description does.

The generated types follow the description. When the description changes, they change. That's great at the edge of your service and less great in the middle of your business logic.

So keep the types of your storage and your business logic separate, and convert at the edge of each handler. A change of the API then touches the conversions and nothing else.

Here a row of the database has plain columns. `TryFrom` and `From` convert between the row and the product of the API. A handler then writes `row.try_into()?` and `ProductRow::from(jar)`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:storage}}
```

The two directions differ:

- **Into the API** the conversion parses, because `sku` is a [checked type](types-checked.md). A stored SKU that the `pattern` refuses is an `api::BuildError`. `?` in a handler answers `500` for it, which is right: the invalid value came from your own data.
- **Out of the API** the conversion can't fail. A checked value is always valid text.

Put the row derive of your database library on `ProductRow`. Don't add it to the generated types through `derives`. A change of the description would then change how you store the data. And every checked type would need the storage traits too.

Next: [charge exact amounts](recipe-decimal.md).
