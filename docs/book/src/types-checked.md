# Checked types

Here's a question: where do you check that a SKU is valid? In the handler? In the service below it? In both, to be safe?

With Honig the answer is "nowhere". A checked type is a type that only a valid value can have. Honig writes one for each constrained string or number. So your handler never sees an invalid SKU, and your client can't send one.

## Which schemas become checked types

| Schema | Keywords that make it a checked type |
|---|---|
| String | `pattern`, `minLength`, `maxLength` |
| Number | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf` |

The catalog of the [tutorial](tutorial-server.md) has a jar of honey with a SKU:

```yaml
{{#include ../../../examples/shop/openapi.yaml:jar}}
```

`try_from` parses a value into the type. It fails with the first keyword that the value breaks. Decoding does the same:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:pattern}}
```

Where does the name `JarSku` come from? An inline schema gets its name from its place: `JarSku` is the `sku` of `Jar`. In the same way `ListProductsLimit` is the `limit` parameter of `listProducts`.

Since decoding parses too, both sides are covered. A server answers `400` to a request with an invalid value. A client returns a decode error for a response with an invalid value.

`pattern` needs the `regress` feature of Honig. A `pattern` that is not an ECMA-262 regular expression fails generation.

## Use a checked value

You might expect a wrapper type to get in your way. It doesn't. A checked type behaves as its value:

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

- **Parsing.** A setter of the builder accepts a number for a checked number and a `&str` for a checked string, and parses it. In a struct literal, `try_into` does the same.
- **The error.** A failure points to the field with a JSON pointer, just as a refused request does. An example is ``/sku: does not match `^[A-Z]{3}-[0-9]{4}$` ``.

## Handle the error

`try_from`, `parse` and `build` all fail with `api::BuildError`.

In a handler you can just use `?`. It turns a `BuildError` into a `500`. That status is the right one: the inputs of a handler are already valid, so an invalid value at this point came from your own data.

## Build a constant

Do you always send the same fixed value, such as a standard note on an order? Then check it once, when the crate builds. That's what `from_static` is for.

The catalog has no such string. The [storefront](authentication.md#two-credentials-at-once) of the shop has one: the gift note of an order.

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:gift-note}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:constant}}
```

`GIFT_NOTE` is a checked value, and nothing is parsed at run time. Try a text of more than 40 characters and the crate doesn't build: the compiler reports the `expect` with its message `a gift note`.

Only a string whose constraints are `minLength` and `maxLength` has `from_static`. A `pattern` or a `format` can't be matched in a constant.

## Defaults

A `default` of the description is already a checked value in the field that starts at it. You don't parse it.

Honig looks at your defaults while it generates:

- A `default` that its own schema refuses fails generation.
- A default that Honig can't decode, such as one inside a `format` or a union, gets a warning. The field then has no default.

## How keywords apply

A few rules for the edge cases:

- Integers are exact. A fractional bound rounds inward. `multipleOf: 2.5` on an integer accepts the multiples of 5.
- An impossible bound fails generation, such as `maximum: -1` on a `uint8`.
- `format: byte`: `minLength`, `maxLength` and `pattern` apply to the base64 text.
- A `format` with its own type, such as `uuid` or `date-time`: the same three keywords apply to the text that the value encodes to.
- `x-rust-type`: a constraint applies to the JSON value before [your type](types-custom.md) parses it.

## Whole schemas

Some rules are about a whole value and not about one property. "A sale price needs an end date" is such a rule. These keywords declare them:

| Keyword | Rule |
|---|---|
| `dependentRequired` | A property is required when another one is present. |
| `not` | The value must not match a schema. |
| `contains` | An array must contain an item that matches a schema. |
| `if` with `then` or `else`, beyond the constants of one property | A rule applies only when a condition is true. |
| A `oneOf` with a discriminator that does not pin its branches | Exactly one branch must match. |
| Tuples and `$dynamicRef` | Each position or each binding has its own schema. |

Let's look at one. This product uses `dependentRequired`:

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

No plain struct can express that rule. So `Product` becomes a checked type around a plain struct, `ProductFields`. Decoding and `build` refuse a value that breaks the rule:

| Value | Result |
|---|---|
| `{"name": "Acacia honey"}` | Valid: no `salePrice`, so `saleEnds` can be omitted. |
| `{"name": "Acacia honey", "salePrice": 900, "saleEnds": "2026-12-24"}` | Valid: both are present. |
| `{"name": "Acacia honey", "salePrice": 900}` | Error: `` `saleEnds` is required when `salePrice` is present ``. |

`Product` derefs to `ProductFields`, so `product.name` works as on any struct. The other keywords of the table work the same way.

A type of yours (`x-rust-type`) is never wrapped. It keeps its own invariants.
