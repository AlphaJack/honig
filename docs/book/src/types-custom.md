# Your own types

You can add derives to the generated types and replace a generated type with one of yours.

## Add derives

The `derives` setting adds derives to every type (`"*"`) or to one type by its Rust name:

```toml
[package.metadata.honig.api]
derives = { "*" = ["Hash"], Order = ["sqlx::FromRow"] }
```

Honig skips a derive that the generator already emits. String and integer enums have only unit variants, so derives such as `sqlx::Type` fit them.

## Reuse a type of your crate

Put `x-rust-type` on a schema, and Honig generates no type for it:

```yaml
Money:
  x-rust-type: crate::domain::Money
  type: object
  ...
```

`types::Money` becomes an alias of your type. Your type must meet two conditions:

- It encodes as the schema describes.
- It implements `Debug`, `Clone`, `PartialEq` and the serde traits.

Honig still applies the constraints of the schema to each value that it decodes into your type. Values that your own code builds pass as they are.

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

The `formats` setting maps every `uuid` or `date-time` of the module to one type of yours. See [String formats](types-formats.md#use-a-type-of-your-own).

Next: [the client](client.md).
