# Checked types

A checked type is a type that only a valid value can have. Honig writes one for each constrained string or number. Your handler then never sees an invalid SKU, and your client cannot send one.

## Which schemas become checked types

| Schema | Keywords that make it a checked type |
|---|---|
| String | `pattern`, `minLength`, `maxLength` |
| Number | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf` |

The catalog of the [tutorial](tutorial-server.md) has a product with a SKU:

```yaml
{{#include ../../../examples/shop/openapi.yaml:physical}}
```

`try_from` parses a value into the type. It fails with the first keyword that the value breaks. Decoding does the same:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:pattern}}
```

An inline schema gets its name from its place. `PhysicalSku` is the `sku` of `Physical`. `ListProductsLimit` is the `limit` parameter of `listProducts`.

So a server answers `400` to a request with an invalid value. A client returns a decode error for a response with an invalid value.

`pattern` needs the `regress` feature of Honig. A `pattern` that is not an ECMA-262 regular expression fails generation.

## Use a checked value

A checked type behaves as its value:

| Type | Behaviour |
|---|---|
| Checked string | It derefs to `str` and compares with `&str`. |
| Checked number | It derefs to its number and compares with that number. |

`get` and `into_inner` return the value. `parse` builds a checked value from text.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:checked-use}}
```

## Build a struct with checked fields

[Build a struct](types.md#build-a-struct) shows the four ways to build a value. Two things are specific to a checked field:

- Parsing: a setter of the builder accepts a number for a checked number and a `&str` for a checked string, and parses it. In a struct literal, `try_into` does the same.
- The error: a failure points to the field with a JSON pointer, as a refused request does. An example is ``/sku: does not match `^[A-Z]{3}-[0-9]{4}$` ``.

## Handle the error

`try_from`, `parse` and `build` all fail with `api::BuildError`.

In a handler `?` turns a `BuildError` into a `500`. The inputs of a handler are already valid, so an invalid value there came from the data of the server itself.

## Build a constant

Use `from_static` for a fixed value that your code always sends, such as a standard note on an order.

`try_from` parses at run time, and a `const` cannot call it. `from_static` is a function that the compiler itself can run. The catalog has no such string, so this example is another API. Its `AddNoteBody` is a string with `maxLength: 5`:

```rust
{{#include ../../../tests/e2e/tests/v32_text_bodies.rs:constant}}
```

The crate builds. `NOTE` is a checked value, and nothing is parsed at run time. With `"hello there"` the crate does not build. The compiler reports the `expect` with its message `a note`.

It works in two steps:

1. `from_static` counts the characters. It returns `Some` when the length fits and `None` when it does not.
2. `expect` in a `const` runs while the crate builds. So a `None` is a build error and not a panic at run time.

Only a string whose constraints are `minLength` and `maxLength` has `from_static`. A type with a `pattern` or a `format` has none, because a `pattern` and a `format` cannot be matched in a constant.

## Defaults

A `default` of the description is already a checked value in the field that starts at it.

A `default` that its own schema refuses fails generation. A field cannot start at a value that its type does not allow.

An object or a list as a `default` fills its field too. Honig decodes it at generation into the type of the field. A default that Honig cannot decode there, such as one inside a `format` or a union, is a warning, and the field then has no default.

## How keywords apply

- Integers are exact. A fractional bound rounds inward. `multipleOf: 2.5` on an integer accepts the multiples of 5.
- An impossible bound fails generation, such as `maximum: -1` on a `uint8`.
- `format: byte`: `minLength`, `maxLength` and `pattern` apply to the base64 text.
- A `format` with its own type, such as `uuid` or `date-time`: `pattern`, `minLength` and `maxLength` apply to the text that the value encodes to.
- `x-rust-type`: a constraint applies to the JSON value before [your type](types-custom.md) parses it.

## Whole schemas

Some rules are about a whole value and not about one property. These keywords declare such rules:

| Keyword | Rule |
|---|---|
| `dependentRequired` | A property is required when another one is present. |
| `not` | The value must not match a schema. |
| `contains` | An array must contain an item that matches a schema. |
| `if` with `then` or `else`, beyond the constants of one property | A rule applies only when a condition is true. |
| A `oneOf` with a discriminator that does not pin its branches | Exactly one branch must match. |
| Tuples and `$dynamicRef` | Each position or each binding has its own schema. |

This product uses `dependentRequired`. It needs an end date when it has a sale price:

```yaml
Product:
  type: object
  required:
    - name
  properties:
    name:
      type: string
    salePrice:
      type: integer
    saleEnds:
      type: string
      format: date
  dependentRequired:
    salePrice:
      - saleEnds
```

No struct can express that rule. So `Product` is a checked type around a plain struct, `ProductFields`. Decoding and `build` refuse a value that breaks the rule:

| Value | Result |
|---|---|
| `{"name": "Desk lamp"}` | Valid: no `salePrice` means `saleEnds` can be omitted |
| `{"name": "Desk lamp", "salePrice": 900, "saleEnds": "2026-12-24"}` | Valid: both `salePrice` and `saleEnds` are present |
| `{"name": "Desk lamp", "salePrice": 900}` | Error: `` `saleEnds` is required when `salePrice` is present ``. |

`Product` derefs to `ProductFields`, so `product.name` works as on any struct.

The same happens for every keyword of the table.

A type of yours (`x-rust-type`) is never wrapped. It keeps its own invariants.
