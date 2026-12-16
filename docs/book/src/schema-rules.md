# Schema rules

What Honig does with a schema's less common keywords. Come here when a generated type or a warning surprises you.

## Defaults

A description's `default` is already a checked value in the field that starts at it.

- A `default` that its own schema rejects gets a warning, and the field has no default. JSON Schema only recommends a valid one. In 2.0 and 3.0 a `default` MUST be of its `type`: one of another type fails generation.
- A default that Honig can't decode, such as one inside a `format` or a union, gets a warning. The field then has no default.

## How keywords apply

- Integers are exact. A fractional bound rounds inward. `multipleOf: 2.5` on an integer accepts the multiples of 5.
- A schema that accepts no value fails generation, such as `maximum: -1` on a `uint8`. When only responses use it, generation warns and goes on: a response that must meet it fails to decode.
- `format: byte`: `minLength`, `maxLength` and `pattern` apply to the base64 text.
- A `format` with its own type, such as `uuid` or `date-time`: the same three keywords apply to the text that the value encodes to.
- `x-rust-type`: a constraint applies to the JSON value before [your type](types-custom.md) parses it.
- `pattern` is an ECMA-262 regular expression, read in Unicode mode as JSON Schema asks. A needless escape such as `\_` still works. A pattern that means something else in Unicode mode, such as `\p{Print}`, `{1-20}` or `\A`, fails generation in OAS 3.1 and later. OAS 2.0 and 3.0 ask for ECMA-262 5.1, which has no Unicode mode: there it is checked without, with a warning that says what differs.

## Whole schemas

Some rules are about a whole value and not about one property. These keywords declare them:

| Keyword | Rule |
|---|---|
| `dependentRequired` | A property is required when another one is present |
| `not` | The value must not match a schema |
| `contains` | An array must contain an item that matches a schema |
| `if` with `then` or `else`, beyond the constants of one property | A rule applies only when a condition is true |
| A `oneOf` with a discriminator that does not pin its branches | Exactly one branch must match |
| Tuples and `$dynamicRef` | Each position or each binding has its own schema |

The shop's deal uses `dependentRequired`: a sale price needs the time the sale ends.

```yaml
{{#include ../../../examples/shop/public.yaml:sale}}
```

No plain struct can express that rule. So `Deal` becomes a checked type around a plain struct, `DealProperties`. Decoding and `build` reject a value that breaks the rule:

| Value | Result |
|---|---|
| `{"name": "Chestnut honey", "price": "7.50", "percentOff": 10}` | Valid: no `salePrice`, so `saleEnds` can be omitted |
| `{.., "salePrice": "6.00", "saleEnds": "2026-12-24T18:00:00Z"}` | Valid: both are present |
| `{.., "salePrice": "6.00"}` | Error: `` `saleEnds` is required when `salePrice` is present `` |

`deal.as_ref()` returns its `DealProperties`, so `deal.as_ref().name` is a field. The table's other keywords work the same way.

A type of yours (`x-rust-type`) is never wrapped. It keeps its own invariants.

## Ambiguous branches

`generate` reports a union whose branches overlap, and each warning says how to tell the branches apart:

| Description | Generation | Run time |
|---|---|---|
| One object branch of an `anyOf` declares every property of another | Nothing | The value decodes as the branch that keeps all of its properties; nothing is lost |
| Two object branches of an `anyOf` of objects only each declare a property that the other lacks | Nothing | The type is a struct of one `Option` per branch, and a value decodes into every branch that accepts it |
| The same, in an `anyOf` that also has a branch of another kind | Warning | Silent for a value with both properties; it decodes as the first branch, and the property of the second is dropped |
| One value can match two object branches of a `oneOf` without a discriminator | Warning | Error for such a value: `` matches 2 of `oneOf`, not exactly one `` |
| Only the discriminator property separates the branches of a `oneOf`, and no branch pins it | Warning | Error for a value that fits both branches: `` matches 2 of `oneOf`, not exactly one `` and a `400` from a server; a value that fits one branch decodes |
| Two branches of a `oneOf` are the same schema except for annotations such as `title` | Warning | Error for every value of that schema, with the same message; values of the other branches decode |
| Every branch of a `oneOf` has such a twin | Error, or a warning when only responses use it | Error for every value |

## Conditional schemas

`if`/`then` blocks that test one property against constants become an enum, like a `oneOf` with a discriminator:

```yaml
{{#include ../../../tests/fixtures/v32/conditional.yaml:notify}}
```

The result is the enum `Notify` with the variants `Email(NotifyEmail)`, `Sms(NotifySms)` and `Else(NotifyElse)`. `NotifyEmail` has a required `email`, checked as an email address.

- `Else` contains every value that no `if` tests. Its type has the base properties.
- A lone `if`/`then`/`else` becomes the same kind of enum. Its `else` is the `Else` variant. `else: false` leaves no `Else`.
- An `if` on `enum: [email, mail]` gives one variant for both values: `EmailOrMail`.
- A condition that no type can express, such as a range or a `not`, still applies. The server rejects a request that breaks it.

## Generic schemas

Honig writes one type per binding of a `$dynamicRef` generic. Here `Page` leaves its item open and `ProductPage` binds it to `Product`:

```yaml
{{#include ../../../tests/fixtures/v32/generics.yaml:page}}
```

`ProductPage` is a struct with `items: Vec<Product>`.

A recursive generic works in the same way. A `Tree` bound to `string` becomes `StringTree { value: String, children: Vec<StringTree> }`.

## Schemas that refer to themselves

A schema that refers back to itself through `properties` or `items` is a recursive type. One that refers back only through `allOf`, `anyOf`, `then`, `else` or `dependentSchemas` has no defined meaning, because matching a value against it never ends. `generate` warns or fails:

| Description | Result |
|---|---|
| `Amount: {anyOf: [{$ref: Amount}, {type: integer}]}` | Warning: the reference counts as a schema that accepts no value, so `Amount` is an integer |
| `{allOf: [{$ref: Amount}]}` | Generation fails: nothing is left |
| A reference back through `oneOf`, `not` or `if` | Generation fails: a branch that accepts nothing changes what the other branches mean |

## Untyped JSON

JSON that the description leaves untyped is a `serde_json::Value`:

- An object's undeclared properties with `keep_unknown_properties = true`.
- A `{}` schema and an `additionalProperties` without a type.
- An open union's `Other` variant.

> [!WARNING]
> A number in such a value can lose precision. That happens when it is larger than a `u64` or has more than about 17 significant digits. To keep a number exact, declare it with [`format: decimal`](types-formats.md#carry-a-decimal-exactly).

Next: [format types](formats.md).
