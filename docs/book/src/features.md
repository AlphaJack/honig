# Cargo features

You turn on the cargo features of the `honig` dependency in your `Cargo.toml`. You rarely have to choose them by hand: when the generated code needs a feature that is off, `generate` stops and prints the `cargo add honig -F ...` line that turns it on.

The last column says when you need each feature:

{{#include generated/features.md}}

A feature of a library fixes the major version of that library for your crate. `cargo tree -d` lists a library that is built twice. `tracing-opentelemetry` is the strictest: see [Trace context](observability.md#trace-context).

[Adapters](adapters.md) shows each adapter in use.
