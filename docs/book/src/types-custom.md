# Your own types

You can add derives to the generated types and replace a generated type with one of yours.

## Add derives

The `derives` setting adds derives to every type (`"*"`) or to one type by its Rust name:

```toml
{{#include ../manifests/derives.toml}}
```

Honig skips a derive that the generator already emits. String and integer enums have only unit variants, so derives such as `sqlx::Type` fit them.

A module with only a client or only a server derives on a struct that only request bodies use just the serde trait of its side: `Serialize` in a client, `Deserialize` in a server. Each one that it leaves out is one impl less to compile. List the other trait in `derives` to add it back, also to the types that the struct refers to.

## Reuse a type of your crate

Put `x-rust-type: crate::domain::Money` on a schema `Money`, and Honig generates no type for it. `types::Money` becomes an alias of your type. Your type must meet two conditions:

- It encodes as the schema describes.
- It implements `Debug`, `Clone`, `PartialEq` and the serde traits.

Honig still applies the constraints of the schema to each value that it decodes into your type. Values that your own code builds pass as they are.

## Reuse a type of another crate

A type from another crate uses the object form:

```yaml
{{#include ../../../tests/fixtures/v32/coverage.yaml:crate-type}}
```

Honig uses the type only when your crate depends on that crate. Otherwise it warns and generates the type.

## Replace the type of a format

The `formats` setting maps every `uuid` or `date-time` of the module to one type of yours. See [String formats](types-formats.md#use-a-type-of-your-own).

Next: [request handling](request-handling.md).
