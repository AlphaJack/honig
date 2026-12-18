# Match on a oneOf or an anyOf

A `oneOf` or `anyOf` becomes a Rust enum with one variant per branch. An `anyOf` of objects that one value can match together is a struct instead. In this example the product of the shop, a `oneOf` of a jar and a course, is the union: we wrap a jar into a product, get it back and decode both branches.

## Run it

```console
{{#include generated/run/unions.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/unions.rs}}
```

## What a union has

The program uses both shortcuts of a union. `into` wraps a branch, so `honey.into()` is a product. A method such as `name()` returns a property that every branch requires with the same Rust type. Any other property, such as `raw` of a jar, needs a `match`. `From` exists only when no two branches have the same Rust type, since it couldn't tell which variant a value belongs to.

## Know which branch a value selects

A `oneOf` needs exactly one branch to accept a value. The branches of the shop's `Product` each pin `kind` with a `const`, so a value selects its branch by its `kind`, and `candle` selects none:

```yaml
{{#include ../../../examples/shop/internal.yaml:product-union}}
```

An `anyOf` accepts a value that any branch accepts, and the branch that keeps the most of its properties wins. When two object branches each declare a property that the other lacks, one value can be both: the type is then a struct of one `Option` per branch.

A union is closed. A value that no branch accepts fails decoding, as the candle does. A union has an `Other(serde_json::Value)` variant only when a branch accepts any value, such as `{}`.

A schema with `properties` or `items` but no `type` is such a union too. Those keywords apply to objects or arrays only, and any other value is valid. So `{properties: {sku: {type: string}}}` becomes an `Object` variant beside `Other`. Add `type: object` to get a plain struct.

## Find more rules of unions

`generate` warns about branches that overlap. [Schema rules](schema-rules.md#ambiguous-branches) explains each warning, and also `if`/`then` schemas, generic schemas and schemas that refer to themselves.

Next: [call an API with the generated client](client.md).
