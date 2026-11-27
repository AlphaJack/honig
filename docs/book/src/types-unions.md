# Unions and conditions

A `oneOf` or `anyOf` becomes a Rust enum with one variant per branch. This page explains how a value selects its branch and which descriptions get a warning.

## How a value selects its branch

| Keyword | Rule |
|---|---|
| `anyOf` | The first branch that decodes the value wins. All keywords of the branch count. |
| `oneOf` | Honig decodes every branch. Exactly one branch must accept the value. |

A union is closed. A value that no branch accepts fails decoding.

A union has an `Other(serde_json::Value)` variant only when the schema itself accepts any value. That is the case for a branch of `{}` and for keywords such as `properties` without a `type`. A value of another kind is then valid.

## Ambiguous branches

Honig warns when the branches of a union overlap:

| Description | Result | Fix |
|---|---|---|
| One value can match two object branches of an `anyOf`, or of a `oneOf` without a discriminator. | The first branch keeps the value. Properties that only the second branch declares are dropped. | Make the branches differ. See the list below. |
| Only the discriminator property separates the branches of a `oneOf`, and no branch pins it. | A warning. | Pin the property with `const` in each branch. |
| Two branches of a `oneOf` are the same schema except for annotations such as `title`. | Both branches accept the value, so the `oneOf` refuses every value of that schema. | Remove one of the two branches. |
| Every branch of a `oneOf` has such a twin. | The `oneOf` refuses every value. Generation fails. | Remove the duplicate branches. |

Each of these differences separates two object branches:

- a required property that the other branch lacks or declares with another type
- a `const` tag
- `additionalProperties: false` on one branch

## Conditional schemas

`if`/`then` blocks that test one property against constants become an enum, like a `oneOf` with a discriminator:

```yaml
Notify:
  type: object
  properties: {type: {type: string}}
  allOf:
    - {if: {properties: {type: {const: email}}}, then: {required: [email], properties: {email: {type: string}}}}
    - {if: {properties: {type: {const: sms}}},   then: {required: [phone], properties: {phone: {type: string}}}}
```

The result is `enum Notify { Email(NotifyEmail), Sms(NotifySms), Otherwise(NotifyOtherwise) }`. `NotifyEmail` has a required `email: String`.

- `Otherwise` contains every other value. Its type has the base properties.
- A lone `if`/`then`/`else` becomes the same kind of enum. `else` is the `Otherwise` variant. `else: false` leaves no `Otherwise`.
- An `if` on `enum: [email, mail]` gives one variant for both values: `EmailOrMail`.
- A condition that no type can express, such as a range or a `not`, is still enforced. The server validates it on every request.

## Generic schemas

Honig writes one type per binding of a `$dynamicRef` generic:

- `ProductPage: {$ref: Page, $defs: {item: {$dynamicAnchor: item, $ref: Product}}}` becomes a struct with `items: Vec<Product>`.
- A recursive `Tree<T>` bound to `string` becomes `StringTree { value: String, children: Vec<StringTree> }`.

## Schemas that refer to themselves

A schema can refer back to itself through `properties` or `items`. That is a recursive type.

A schema that refers back to itself only through `allOf`, `anyOf`, `then`, `else` or `dependentSchemas` has no defined meaning (JSON Schema 2020-12 section 9.4.1). Validation of one value never ends. Honig handles it in this way:

| Description | Result |
|---|---|
| `Amount: {anyOf: [{$ref: Amount}, {type: integer}]}` | A warning. The reference counts as a schema that accepts no value, so `Amount` is an integer. |
| `{allOf: [{$ref: Amount}]}`, where nothing is left | Generation fails. |
| A reference back through `oneOf`, `not` or `if` | Generation fails. A branch that accepts nothing changes what the other branches mean. |
