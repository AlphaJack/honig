# Schema rules

What Honig does with the less common keywords of a schema. Come here when a generated type or a warning surprises you.

## What Honig is tested against

- The JSON Schema Test Suite: each case becomes a property of a generated type, and the type must decode every valid instance and refuse every invalid one. Generated types pass 2052 of its 2082 tests for 2020-12. `tests/fixtures/json-schema-test-suite.known` lists each test that fails with its reason, and the run fails when that list is no longer true.
- The OpenAPI test suites of 3.1 and 3.2: every valid description loads without an error, and every invalid one fails with an error.

## Defaults

A `default` of the description is already a checked value in the field that starts at it.

- A `default` that its own schema refuses gets a warning, and the field has no default. JSON Schema only recommends a valid one. In 2.0 and 3.0 a `default` MUST be of its `type`: one of another type fails generation.
- A default that Honig can't decode, such as one inside a `format` or a union, gets a warning. The field then has no default.

## How keywords apply

- Integers are exact. A fractional bound rounds inward. `multipleOf: 2.5` on an integer accepts the multiples of 5.
- An impossible bound fails generation, such as `maximum: -1` on a `uint8`.
- `format: byte`: `minLength`, `maxLength` and `pattern` apply to the base64 text.
- A `format` with its own type, such as `uuid` or `date-time`: the same three keywords apply to the text that the value encodes to.
- `x-rust-type`: a constraint applies to the JSON value before [your type](types-custom.md) parses it.

## Whole schemas

Some rules are about a whole value and not about one property. These keywords declare them:

| Keyword | Rule |
|---|---|
| `dependentRequired` | A property is required when another one is present. |
| `not` | The value must not match a schema. |
| `contains` | An array must contain an item that matches a schema. |
| `if` with `then` or `else`, beyond the constants of one property | A rule applies only when a condition is true. |
| A `oneOf` with a discriminator that does not pin its branches | Exactly one branch must match. |
| Tuples and `$dynamicRef` | Each position or each binding has its own schema. |

This product uses `dependentRequired`: a sale price needs an end date.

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

No plain struct can express that rule. So `Product` becomes a checked type around a plain struct, `ProductProperties`. Decoding and `build` refuse a value that breaks the rule:

| Value | Result |
|---|---|
| `{"name": "Acacia honey"}` | Valid: no `salePrice`, so `saleEnds` can be omitted. |
| `{"name": "Acacia honey", "salePrice": 900, "saleEnds": "2026-12-24"}` | Valid: both are present. |
| `{"name": "Acacia honey", "salePrice": 900}` | Error: `` `saleEnds` is required when `salePrice` is present ``. |

`product.as_ref()` returns its `ProductProperties`, so `product.as_ref().name` reads a field. The other keywords of the table work the same way.

A type of yours (`x-rust-type`) is never wrapped. It keeps its own invariants.

## Ambiguous branches

`generate` reports a union whose branches overlap:

| Description | At generation | At run time | Fix |
|---|---|---|---|
| One object branch of an `anyOf` declares every property of another. | Nothing. | The value decodes as the branch that keeps all of its properties. Nothing is lost. | None needed. |
| Two object branches of an `anyOf` of objects only each declare a property that the other lacks. | Nothing. | The type is a struct of one `Option` per branch, and a value decodes into every branch that accepts it ([Objects that overlap](types-unions.md#objects-that-overlap)). | None needed. |
| The same, in an `anyOf` that also has a branch of another kind. | Warning. | Silent for a value with both properties. It decodes as the first branch, and the property of the second is dropped. | Make the branches differ. See the list below. |
| One value can match two object branches of a `oneOf` without a discriminator. | Warning. | Error for such a value: `matches 2 of oneOf, not exactly one`. | Make the branches differ. See the list below. |
| Only the discriminator property separates the branches of a `oneOf`, and no branch pins it. | Warning. | Error for a value that fits both branches: `matches 2 of oneOf, not exactly one`. A server answers `400`. A value that fits one branch decodes. | Pin the property with `const` in each branch. |
| Two branches of a `oneOf` are the same schema except for annotations such as `title`. | Warning. | Error for every value of that schema, with the same message. Values of the other branches decode. | Remove one of the two branches. |
| Every branch of a `oneOf` has such a twin. | Error. | Nothing runs. | Remove the duplicate branches. |

Any one of these differences separates two object branches:

- a required property that the other branch lacks or declares with another type
- a `const` tag
- `additionalProperties: false` on one branch

## Conditional schemas

`if`/`then` blocks that test one property against constants become an enum, like a `oneOf` with a discriminator:

```yaml
Notify:
  type: object
  properties:
    type:
      type: string
  allOf:
    - if:
        properties:
          type:
            const: email
      then:
        required:
          - email
        properties:
          email:
            type: string
    - if:
        properties:
          type:
            const: sms
      then:
        required:
          - phone
        properties:
          phone:
            type: string
```

The result is `enum Notify { Email(NotifyEmail), Sms(NotifySms), Else(NotifyElse) }`. `NotifyEmail` has a required `email: String`.

- `Else` contains every value that no `if` tests. Its type has the base properties.
- A lone `if`/`then`/`else` becomes the same kind of enum. Its `else` is the `Else` variant. `else: false` leaves no `Else`.
- An `if` on `enum: [email, mail]` gives one variant for both values: `EmailOrMail`.
- A condition that no type can express, such as a range or a `not`, still applies. The server refuses a request that breaks it.

## Generic schemas

Honig writes one type per binding of a `$dynamicRef` generic. Here `Page` leaves its item open and `ProductPage` binds it to `Product`:

```yaml
Page:
  type: object
  required:
    - items
  properties:
    items:
      type: array
      items:
        $dynamicRef: '#item'
  $defs:
    item:
      $dynamicAnchor: item
ProductPage:
  $ref: '#/components/schemas/Page'
  $defs:
    item:
      $dynamicAnchor: item
      $ref: '#/components/schemas/Product'
```

`ProductPage` is a struct with `items: Vec<Product>`.

A recursive generic works in the same way. A `Tree` bound to `string` becomes `StringTree { value: String, children: Vec<StringTree> }`.

## Schemas that refer to themselves

A schema that refers back to itself through `properties` or `items` is a recursive type. One that refers back only through `allOf`, `anyOf`, `then`, `else` or `dependentSchemas` has no defined meaning, because matching a value against it never ends:

```yaml
Amount:
  anyOf:
    - $ref: '#/components/schemas/Amount'
    - type: integer
```

`generate` warns here, and `Amount` is `i64`:

| Description | Result |
|---|---|
| `Amount: {anyOf: [{$ref: Amount}, {type: integer}]}` | Warning: the reference counts as a schema that accepts no value, so `Amount` is an integer. |
| `{allOf: [{$ref: Amount}]}` | Generation fails: nothing is left. |
| A reference back through `oneOf`, `not` or `if` | Generation fails: a branch that accepts nothing changes what the other branches mean. |

## Untyped JSON

JSON that the description leaves untyped is a `serde_json::Value`:

- The undeclared properties of an object with `keep_unknown_properties = true`.
- A `{}` schema and an `additionalProperties` without a type.
- The `Other` variant of an open union.

> [!WARNING]
> A number in such a value can lose precision. That happens when it is larger than a `u64` or has more than about 17 significant digits. To keep a number exact, declare it with [`format: decimal`](types-formats.md#carry-a-decimal-exactly).

Next: [format types](formats.md).
