# Cargo features

Find which feature of `honig` to turn on for what you need.

You turn on the cargo features of the `honig` dependency in your `Cargo.toml`. You rarely have to choose them by hand: when the generated code needs a feature that is off, `generate` stops and prints the `cargo add honig --features ...` line that turns it on.

The last column says when you need each feature:

{{#include generated/features.md}}

A feature of a library fixes the major version of that library for your crate. With another version cargo builds two copies of the library, and their types don't match. `cargo tree --duplicates` lists a library that is built twice. `tracing-opentelemetry` is the strictest: see [Trace context](observability.md#carry-a-trace-across-services).

[Adapters](adapters.md) shows each adapter in use.

Next: [names](names.md).
