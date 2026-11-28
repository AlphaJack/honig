# Store API values in a database

Keep the types of your database plain and parse them into the API types in the handler. Three reasons support this:

- Different promises. A generated type such as `PhysicalSku` accepts only what the description allows on the wire. A column contains what you stored, possibly under an older version of the description.
- One place decides. The API decides in the handler what it serves. A pattern that you tighten for new clients does not break the old rows.
- No dependency on Honig. Your database crate does not depend on the crate of the generated module.

The `Physical` product of the catalog has a SKU with a `pattern`:

```yaml
{{#include ../../../examples/shop/openapi.yaml:physical}}
```

A row stores the SKU as text. The API type needs the checked SKU, so the parsing cannot be forgotten:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/recipes.rs:storage}}
```

A constraint in a migration makes the database itself refuse a malformed SKU from every service that writes to it:

```sql
ALTER TABLE products ADD CONSTRAINT sku_format CHECK (sku ~ '^[A-Z]{3}-[0-9]{4}$');
```
