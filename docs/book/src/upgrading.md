# OpenAPI upgrades

Honig generates from OpenAPI 3.2 only. It upgrades a 2.0, 3.0 or 3.1 description one version at a time. Most of a description stays unchanged.

`cargo honig generate` prints a warning for each change on this page. `--quiet` hides the warnings.

## Swagger 2.0 to 3.0

{{#include generated/upgrade-v20.md}}

## OpenAPI 3.0 to 3.1

{{#include generated/upgrade-v30.md}}

## OpenAPI 3.1 to 3.2

{{#include generated/upgrade-v31.md}}

## Every version

{{#include generated/upgrade-any.md}}
