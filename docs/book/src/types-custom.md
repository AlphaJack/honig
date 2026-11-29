# Your own types

The generated types are a good default. But sometimes you want more: a `sqlx` derive on a struct, or your own `Money` type in place of a generated one. This page shows both.

## Add derives

The `derives` setting adds derives to every type (`"*"`) or to one type by its Rust name:

```toml
[package.metadata.honig.api]
derives = { "*" = ["Hash"], Order = ["sqlx::FromRow"] }
```

Honig skips a derive that the generator already emits, so you can't add one twice.

String and integer enums have only unit variants and are `Copy`. So derives that need unit-only enums fit them, such as `sqlx::Type`.

## Reuse a type of your crate

Do you already have a type for a schema? Put `x-rust-type` on the schema, and Honig generates no type for it:

```yaml
Money:
  x-rust-type: crate::domain::Money
  type: object
  ...
```

`types::Money` becomes an alias of your type. Your type must meet two conditions:

- It encodes as the schema describes.
- It implements `Debug`, `Clone`, `PartialEq` and the serde traits.

The constraints of the schema still protect you. Honig applies them to each value that it decodes into your type, so a value that breaks a constraint is refused before your type parses it. Values that your own code builds or sends pass as they are.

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

Want one type of yours for every `uuid` or `date-time` of the module? The `formats` setting does that. See [String formats](types-formats.md#your-own-types).
