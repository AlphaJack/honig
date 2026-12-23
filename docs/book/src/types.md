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

### Builders

`types::builders` has a struct for each type, with one field per required property. We write it as a literal, so each value stands beside the property that it sets. An optional property has a setter, and `build` returns the value. A field and a setter accept anything that converts into the type of their property.

When the description adds a required property, the literal misses a field and your code stops compiling until you set it. A reordered description changes nothing.

### New

`new` accepts the required properties in order. A struct has it only when it can't fail and when no two required properties have the same Rust type. The second rule stops a silent bug: with a `new` that accepts a name and a SKU, both strings, a reordered description would swap your arguments.

### Literals of the type itself

A literal such as `types::JarRequest { .. }` and `serde_json` also build a value. Keep them for tests: a literal breaks when the description adds an optional property, and decoding fails only at run time.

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

A name in `required` that `properties` doesn't declare is a field too. It accepts what `additionalProperties` allows: any `serde_json::Value` when the schema doesn't say.

A missing optional array is `None`, not an empty `Vec`, so "not sent" and "sent empty" stay apart.

## Accept values that the description does not list

String and integer enums are closed, as `renamed` shows above. Two settings of the module's table in `Cargo.toml` decide what your code does with a value that the description doesn't list:

| Setting | Effect |
|---|---|
| `keep_unknown_properties = true` | The undeclared properties of an object without `additionalProperties` go into a map, so a value keeps them when you send it back |
| `client = { allow_unknown_values = true }` | A client's responses accept what a server added: an unlisted enum value or union branch decodes as `Other`; requests stay strict |

Next: [reject an invalid value when you parse it](types-checked.md).
