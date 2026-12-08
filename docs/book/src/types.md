# Types

Honig writes one Rust type per schema of your description. In this example we build a product of the shop's catalog, watch a type refuse a value and read values back. [Schema to type](schema-types.md) lists which type each schema becomes.

## Run it

```console
$ cargo run --package shop --example types
built:     {"kind":"jar","name":"Acacia honey","raw":true,"sku":"ACA-0042"}
new:       {"kind":"jar","name":"Clover honey"}
refused:   /sku: does not match `^[A-Z]{3}-[0-9]{4}$`
sku:       ACA-0042 (starts with ACA: true)
product:   Acacia honey has the id 7
kind:      a jar, raw: Some(true)
seats:     not stated
seats:     no limit
seats:     3 left
event:     created (renamed is refused: true)
```

## The program

```rust
{{#include ../../../examples/shop/examples/types.rs}}
```

## Build a struct

The builder is the way to start. It has one setter per property, and a setter accepts anything that parses into its field, such as a `&str` for a `String`. You can't forget a required property: only a builder with all of them set has a `build` method. A required property that is not set yet has the type `honig::Unset` in the builder, so a compiler error about a missing `build` shows `Unset` in its place. So when the description adds a required property, your code stops compiling until you set it.

`build` returns a `Result` only when a field can fail to parse: a checked type, a format or a decimal. Adding a `pattern` to a field later turns `build` into a `Result`, and your code stops compiling where it has to handle the error.

### `new`

`new` accepts the required properties in order. A struct has it only when no required property is a checked type, so `new` can't fail, and when no two required properties have the same Rust type. The second rule stops a silent bug: with `new(name, sku)` and two strings, a reordered description would swap your arguments.

A struct literal and `serde_json::from_str` also build a value; a client decodes only the types that a response uses ([Add derives](types-custom.md#add-derives)). A literal breaks when the description adds an optional property. Decoding turns every mistake into a run-time error. Keep both for tests.

## Tell request and response types apart

A property marked `readOnly`, such as the `id` of a product, is set by the server. One marked `writeOnly`, such as a password, is sent by a client and never returned. Honig turns such a schema into two types: `Jar` for responses and `JarRequest` for request bodies. A client can't send an `id`, and a response can't leak a password.

`Product::from_request(request, id)` moves every field of the request into the response. Its other arguments are the properties that only a response has.

## Leave out or null a property

| The property is | Rust type | Missing | `null` |
|---|---|---|---|
| Required and not nullable | `T` | Error | Error |
| Optional | `Option<T>` | `None` | Error |
| Required and nullable | `Option<T>` | Error | `None` |
| Optional and nullable | `api::Nullable<T>` | `Absent` | `Null` |

A missing optional array is `None`, not an empty `Vec`, so "not sent" and "sent empty" stay apart.

## Accept values that the description does not list

String and integer enums are closed, as `renamed` shows above. Two settings decide what your code does with a value that the description doesn't list:

| Setting | Effect |
|---|---|
| `keep_unknown_properties = true` | The undeclared properties of an object without `additionalProperties` go into a map, so a value keeps them when you send it back. |
| `client = { allow_unknown_values = true }` | A client's responses accept what a server added: an unlisted enum value or union branch decodes as `Other`. Requests stay strict. |

A closed object, one with `additionalProperties: false`, refuses an undeclared property unless `allow_unknown_values` applies to the response.

Next: [checked types](types-checked.md).
