<!-- Generated from src/upgrade/v30_to_v31.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

Schemas move from the 3.0 dialect to JSON Schema 2020-12.

| OpenAPI 3.0 | OpenAPI 3.1 |
| --- | --- |
| `nullable: true` | `"null"` in `type`, in `enum` or in an `anyOf` branch |
| Boolean `exclusiveMinimum` and `exclusiveMaximum` | Their numeric form |
| `example` in a schema | `examples: [example]` |
| `x-jsonschema-*` extensions | The JSON Schema keywords they carry |
| `x-oai-license-identifier` | The license `identifier` |

What is lost:

- `allowEmptyValue` and `allowReserved` on a header. 3.0 allowed them there without effect. 3.1 has neither.
- `allowReserved` on a parameter that is not in the query: 3.0 allowed it there without effect. Left out with a
  warning, as 3.2 would apply it.
- A registered extension whose field is also set. The field wins.
