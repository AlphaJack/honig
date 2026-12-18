# Build values of the generated types

Honig writes one Rust type per schema of your description. In this example we build a product of the shop's catalog, watch a type reject a value and get values back. [Schema to type](schema-types.md) lists which type each schema becomes.

## Run it

```console
{{#include generated/run/types.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/types.rs}}
```

## Build a struct

### Typestate builders

`builder` accepts each property by name, through one setter per property. A setter accepts anything that parses into its field. A builder has `build` only once every required property is set, so when the description adds a required property, your code stops compiling until you set it.

### New

`new` accepts the required properties in order. A struct has it only when it can't fail and when no two required properties have the same Rust type. The second rule stops a silent bug: with a `new` that accepts a name and a SKU, both strings, a reordered description would swap your arguments.

### Struct literals

A struct literal and `serde_json` also build a value. Keep them for tests: a literal breaks when the description adds an optional property, and decoding fails only at run time.

## Tell request and response types apart

A property marked `readOnly`, such as the `id` of a product, is set by the server. One marked `writeOnly`, such as a password, is sent by a client and never returned. Honig turns such a schema into two types: `Jar` for responses and `JarRequest` for request bodies. A client can't send an `id`, and a response can't leak a password. A schema that no request carries gets only the response type.

`Product::from_request` turns a request into its response, with the `id` that the server chose.

## Leave out or null a property

| Property | Rust type | When missing | When `null` |
|---|---|---|---|
| Required and not nullable | `T` | Error | Error |
| Optional | `Option<T>` | `None` | Error |
| Required and nullable | `Option<T>` | Error | `None` |
| Optional and nullable | `api::Nullable<T>` | `Absent` | `Null` |

A missing optional array is `None`, not an empty `Vec`, so "not sent" and "sent empty" stay apart.

## Accept values that the description does not list

String and integer enums are closed, as `renamed` shows above. Two settings of the module's table in `Cargo.toml` decide what your code does with a value that the description doesn't list:

| Setting | Effect |
|---|---|
| `keep_unknown_properties = true` | The undeclared properties of an object without `additionalProperties` go into a map, so a value keeps them when you send it back |
| `client = { allow_unknown_values = true }` | A client's responses accept what a server added: an unlisted enum value or union branch decodes as `Other`; requests stay strict |

Next: [reject an invalid value when you parse it](types-checked.md).
