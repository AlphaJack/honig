<!-- Generated from src/upgrade/v31_to_v32.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| OpenAPI 3.1 | OpenAPI 3.2 |
| --- | --- |
| array-form `items` under a `$schema` of JSON Schema 2019-09 or older | `prefixItems` |
| `dependencies` (JSON Schema draft 7 and older) | `dependentRequired` and `dependentSchemas` |
| an object where an array is required | an array of its values |
| `xml.attribute` and `xml.wrapped` | `xml.nodeType`. With both, `attribute` wins |
| `x-tagGroups` | `tags[].parent`, only when the mapping is unambiguous |
| registered `x-oai-*` extensions | the 3.2 fields they carry: `$self`, `additionalOperations`, `itemSchema`, `itemEncoding`, `prefixEncoding`, `encoding`, `dataValue`, `serializedValue`, the `name` of a server, the `summary` of a response and the `deprecated` and device authorization flow of a security scheme |

What is lost:

- `allowReserved` on a parameter that is not in the query. It was inactive in 3.1 and would change meaning in 3.2.
