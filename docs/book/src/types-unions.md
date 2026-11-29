# Unions and conditions

"A product is physical or digital." In OpenAPI that's a `oneOf`. In Rust it's an enum, and that's exactly what Honig gives you: one variant per branch.

This page shows how to use such an enum, how a value selects its branch and what Honig warns you about.

## Use a union in Rust

The product of the tutorial catalog is a `oneOf` of a physical and a digital product. Build the struct of one branch and wrap it in its variant. Get it back out with a `match`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:union}}
```

## How a value selects its branch

When JSON arrives, which variant does it become? That depends on the keyword:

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
    - $ref: '#/components/schemas/Physical'
    - $ref: '#/components/schemas/Digital'
```

A value with `"kind": "digital"` is `Product::Digital`. A value with another `kind` fails decoding.

### A union is closed

A value that no branch accepts fails decoding, as `true` does above. You never get a surprise variant.

There's one case where a union has an `Other(serde_json::Value)` variant: when the schema itself accepts any value. A branch of `{}` does that:

```yaml
Note:
  anyOf:
    - type: integer
    - {}
```

This is `enum Note { Integer(i64), Other(serde_json::Value) }`. The value `true` decodes as `Note::Other`.

## Ambiguous branches

Unions are where descriptions most often go wrong: two branches overlap, and one value fits both. `generate` finds these cases for you. Here's what each one means and how to fix it:

| Description | At generation | At run time | Fix |
|---|---|---|---|
| One object branch of an `anyOf` declares every property of another. | Nothing. | The value decodes as the branch that keeps all of its properties. Nothing is lost. | None needed. |
| Two object branches of an `anyOf` each declare a property that the other lacks. | Warning. | Silent for a value with both properties. It decodes as the first branch, and the property of the second is dropped. | Make the branches differ. See the list below. |
| One value can match two object branches of a `oneOf` without a discriminator. | Warning. | Error for such a value: `matches 2 of oneOf, not exactly one`. | Make the branches differ. See the list below. |
| Only the discriminator property separates the branches of a `oneOf`, and no branch pins it. | Warning. | Error for a value that fits both branches: `matches 2 of oneOf, not exactly one`. A server answers `400`. A value that fits one branch decodes. | Pin the property with `const` in each branch. |
| Two branches of a `oneOf` are the same schema except for annotations such as `title`. | Warning. | Error for every value of that schema, with the same message. Values of the other branches decode. | Remove one of the two branches. |
| Every branch of a `oneOf` has such a twin. | Error. | Nothing runs. | Remove the duplicate branches. |

Any one of these differences separates two object branches:

- a required property that the other branch lacks or declares with another type
- a `const` tag
- `additionalProperties: false` on one branch

The `const` tag is the clearest of the three. The shop's `Product` uses it.

## Conditional schemas

Some descriptions say the same thing with `if`/`then`. When the blocks test one property against constants, you still get an enum, just like a `oneOf` with a discriminator:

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

Do you have a `Page` schema that wraps products in one place and orders in another? With `$dynamicRef` you describe it once. Honig writes one type per binding. Here `Page` leaves its item open and `ProductPage` binds it to `Product`:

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

A schema can refer back to itself through `properties` or `items`. That's a recursive type, and it works.

A schema that refers back to itself only through `allOf`, `anyOf`, `then`, `else` or `dependentSchemas` is different. It has no defined meaning, because matching one value against it never ends:

```yaml
Amount:
  anyOf:
    - $ref: '#/components/schemas/Amount'
    - type: integer
```

`generate` warns here, and `Amount` is `i64`. In general:

| Description | Result |
|---|---|
| `Amount: {anyOf: [{$ref: Amount}, {type: integer}]}` | Warning: the reference counts as a schema that accepts no value, so `Amount` is an integer. |
| `{allOf: [{$ref: Amount}]}` | Generation fails: nothing is left. |
| A reference back through `oneOf`, `not` or `if` | Generation fails: a branch that accepts nothing changes what the other branches mean. |
