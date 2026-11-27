# Your own types

This page shows how to add derives to the generated types and how to replace a generated type with a type of yours.

## Add derives

The `derives` table adds derives to every type (`"*"`) or to one type by its Rust name:

```toml
[package.metadata.honig.api.derives]
"*" = ["Hash"]
Order = ["sqlx::FromRow"]
```

Honig skips a derive that the generator already emits.

String and integer enums have only unit variants and are `Copy`. So derives that need unit-only enums fit them, such as `sqlx::Type`.

## Reuse a type of your crate

Put `x-rust-type` on a schema to use a type that you already have. Honig then generates no type for the schema:

```yaml
Money:
  x-rust-type: crate::domain::Money
  type: object
  ...
```

`types::Money` becomes an alias of your type. Your type must meet two conditions:

- It serializes like the schema.
- It implements `Debug`, `Clone`, `PartialEq` and the serde traits.

Honig validates the constraints of the schema on each value that it decodes into your type. This applies to a body, a parameter and a field. The validation runs before the conversion. Values that your code builds or sends are not validated.

## Reuse a type of another crate

A type from another crate uses the object form:

```yaml
OrderId:
  type: string
  format: uuid
  x-rust-type: {crate: order-ids, version: "*", path: order_ids::OrderId}
```

Honig uses the type only when your crate depends on that crate. Otherwise it warns and generates the type.

## Replace the type of a format

The `formats` setting maps a string format to a type of yours for the whole module. See [String formats](types-formats.md#use-your-own-type-for-a-format).
