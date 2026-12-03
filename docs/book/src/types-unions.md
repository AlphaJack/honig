# Unions

Work with a value that may have one of several shapes.

A `oneOf` or `anyOf` becomes a Rust enum with one variant per branch. An `anyOf` of objects that one value can match together is a struct instead: [Objects that overlap](#objects-that-overlap).

## Use a union in Rust

The product of the tutorial catalog is a `oneOf` of a jar and a course. Build the struct of one branch and wrap it with `into`. Every branch has a `name`, so the union has a `name()` method:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:union}}
```

A property that only some branches have takes a `match`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:union-match}}
```

A union gets `From` for each branch only when no two branches have the same Rust type. It gets a method for a property only when every branch has it, required, with the same Rust type. The discriminator has none: the variant already tells it. A branch far larger than the others is stored in a `Box`, so the enum stays as small as its other branches. `From` still takes the branch itself.

## Know which branch a value selects

| Keyword | Rule |
|---|---|
| `anyOf` | The branch that keeps the most properties of the value wins. |
| `oneOf` | Exactly one branch must accept the value. |

### `anyOf`

```yaml
Price:
  anyOf:
    - type: integer
    - type: string
```

This is `enum Price { Integer(i64), String(String) }`:

| Value | Result |
|---|---|
| `900` | `Price::Integer(900)` |
| `"on request"` | `Price::String("on request")` |
| `true` | Error: `matches no variant`. |

### Objects that overlap

When every branch of an `anyOf` is an object, and one value can match two branches that each declare a property the other lacks, a value is both. So the type is a struct with one `Option` per branch:

```yaml
CardOptions:
  anyOf:
    - $ref: '#/components/schemas/CardSettings'
    - $ref: '#/components/schemas/CardClientSettings'
```

This is `struct CardOptions { settings: Option<CardSettings>, client_settings: Option<CardClientSettings> }`:

| Value | Result |
|---|---|
| `{"installments": 3, "setup_future_usage": "off_session"}` | Both are `Some`, each with its own property. |
| `3` | Error: `matches no branch of anyOf`. |

Encoding writes the properties of every branch that is `Some`. Two branches that give one property different values fail to encode.

### `oneOf`

The branches of the shop's `Product` each pin `kind` with a `const`. So exactly one branch accepts a value:

```yaml
Product:
  oneOf:
    - $ref: '#/components/schemas/Jar'
    - $ref: '#/components/schemas/Course'
```

A value with `"kind": "course"` is `Product::Course`. A value with another `kind` fails decoding.

### A union is closed

A value that no branch accepts fails decoding, as `true` does above. A union has an `Other(serde_json::Value)` variant only when the schema itself accepts any value, as a branch of `{}` does:

```yaml
Note:
  anyOf:
    - type: integer
    - {}
```

This is `enum Note { Integer(i64), Other(serde_json::Value) }`. The value `true` decodes as `Note::Other`.

## Find more rules of unions

`generate` warns about branches that overlap. [Schema rules](schema-rules.md#ambiguous-branches) explains each warning, and also `if`/`then` schemas, generic schemas and schemas that refer to themselves.

Next: [your own types](types-custom.md).
