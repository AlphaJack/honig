# Unions

A `oneOf` or `anyOf` becomes a Rust enum with one variant per branch.

## Use a union in Rust

The product of the tutorial catalog is a `oneOf` of a jar and a course. Build the struct of one branch and wrap it in its variant. Get it back out with a `match`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:union}}
```

## How a value selects its branch

| Keyword | Rule |
|---|---|
| `anyOf` | The branch that keeps the most properties of the value wins. On a tie it is the first of them. |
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

## More rules

`generate` warns about branches that overlap. [Schema rules](schema-rules.md#ambiguous-branches) explains each warning, and also `if`/`then` schemas, generic schemas and schemas that refer to themselves.
