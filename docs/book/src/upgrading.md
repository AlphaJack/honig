# OpenAPI upgrades

Is your description not OpenAPI 3.2 yet? You don't have to convert it. Honig generates from 3.2 only, but it upgrades a 2.0, 3.0 or 3.1 description for you, one version at a time. Most of a description stays unchanged.

This page lists what does change. `cargo honig generate` prints a warning for each change. `--quiet` hides the warnings.

## Swagger 2.0 to 3.0

{{#include generated/upgrade-v20.md}}

## OpenAPI 3.0 to 3.1

{{#include generated/upgrade-v30.md}}

## OpenAPI 3.1 to 3.2

{{#include generated/upgrade-v31.md}}

## Every version

{{#include generated/upgrade-any.md}}

`generate` applies one rule of 3.2 to every version: a path can't contain the same variable twice, as in `/orders/{id}/copies/{id}`. A parameter has one value, so give the second variable its own name.

Next: [AsyncAPI](asyncapi.md).
