# Cargo features

List the cargo features of the `honig` dependency in your `Cargo.toml`. The last column says when the generated code needs each feature:

{{#include generated/features.md}}

`generate` stops when a needed feature is off. It prints the `cargo add honig -F ...` line that turns it on.

A feature of a library fixes the major version of that library for your crate. `cargo tree -d` lists a library that is built twice. `tracing-opentelemetry` is the strictest: see [Trace context](observability.md#trace-context).

An adapter compiles whenever its feature is on. [Adapters](adapters.md) shows each adapter in use.
