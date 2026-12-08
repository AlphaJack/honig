# Build values of the generated types

Honig writes one Rust type per schema of your description. In this example we build a product of the shop's catalog, watch a type refuse a value and read values back. [Schema to type](schema-types.md) lists which type each schema becomes.

## Run it

```console
{{#include generated/run/types.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/types.rs}}
```

## Build a struct

The builder is the way to start: one setter per property, and a setter accepts anything that parses into its field. `build` exists only once every required property is set: a property not set yet shows as `honig::Unset` in the error. So when the description adds a required property, your code stops compiling until you set it. Its doc comment, which your editor shows, says the rest.

### `new`

`new` accepts the required properties in order. A struct has it only when it can't fail and when no two required properties have the same Rust type. The second rule stops a silent bug: with `new(name, sku)` and two strings, a reordered description would swap your arguments.

A struct literal breaks when the description adds an optional property, and decoding with `serde_json` turns every mistake into a run-time error. Keep both for tests.

## Tell request and response types apart

A property marked `readOnly`, such as the `id` of a product, is set by the server. One marked `writeOnly`, such as a password, is sent by a client and never returned. Honig turns such a schema into two types: `Jar` for responses and `JarRequest` for request bodies. A client can't send an `id`, and a response can't leak a password.

`Product::from_request(request, id)` turns a request into its response.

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
