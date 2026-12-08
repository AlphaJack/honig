# Checked types

A checked type is a type that only a valid value can have. Honig writes one for each constrained string or number. So your handler never sees an invalid SKU, and your client can't send one. In this example we parse a SKU and a page size, use them as the values they are and build a gift note that the compiler checks.

## Run it

```console
$ cargo run --package shop --example checked
sku:      ACA-0042 (equals ACA-0042: true)
refused:  does not match `^[A-Z]{3}-[0-9]{4}$`
parsed:   CHE-0250
limit:    20 (under 50: true)
refused:  is greater than the maximum 100
note:     Enjoy your honey!
```

## The program

```rust
{{#include ../../../examples/shop/examples/checked.rs}}
```

## Find which schemas become checked types

| Schema | Keywords that make it a checked type |
|---|---|
| String | `pattern`, `minLength`, `maxLength` |
| Number | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf` |

The jar of the internal API has a SKU with a `pattern`:

```yaml
{{#include ../../../examples/shop/internal.yaml:jar}}
```

An inline schema gets its name from its place: `JarSku` is the `sku` of `Jar`. [Names](names.md) lists every such rule.

A server answers `400` to a request with an invalid value. A client returns a decode error for a response with one.

`pattern` needs the `regress` feature of Honig. A `pattern` that is not an ECMA-262 regular expression fails generation. A `pattern` is read in Unicode mode, as JSON Schema asks. One that compiles only without Unicode mode is checked that way when all that Unicode mode refuses is a needless escape of punctuation, such as `\_`. Any other such `pattern` reads another way without Unicode mode. In a description for OAS 3.1 or later it fails generation with the part that differs: `\p{Print}`, `{1-20}` or `\A`. OAS 2.0 and 3.0 ask for ECMA-262 5.1, which has no Unicode mode, so there it is checked without and a warning says what differs.

## Use a checked value

| Type | Behaviour |
|---|---|
| Checked string | `as_str` returns the text. It compares with `&str`. |
| Checked number | `get` returns the number. It compares with that number. |

`try_from` and `parse` build a checked value, and `into_inner` returns the value and consumes the checked one. They fail with `api::BuildError`, as `build` does. In a handler `?` turns a `BuildError` into a `500`: the inputs of a handler are already valid, so an invalid value there came from your own data.

A setter of a builder accepts a number for a checked number and a `&str` for a checked string, and parses it. Its error points to the field with a JSON pointer, just as a refused request does, such as ``/sku: does not match `^[A-Z]{3}-[0-9]{4}$` ``.

## Build a constant

`from_static` checks a fixed value once, when the crate builds, so nothing is parsed at run time. The gift note of the public API has a `maxLength` of 40: try a longer `GIFT_NOTE` and the compiler reports the `expect` with its message `a gift note`. Only a string whose constraints are `minLength` and `maxLength` has `from_static`. A `pattern` or a `format` can't be matched in a constant.

## Find more rules of checked types

[Schema rules](schema-rules.md) covers defaults, how each keyword applies and rules about a whole value such as `dependentRequired`.

Next: [string formats](types-formats.md).
