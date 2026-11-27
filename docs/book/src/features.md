# Cargo features

You list the cargo features of the `honig` dependency in your `Cargo.toml`. The last column says when the generated code needs each feature:

{{#include generated/features.md}}

`generate` and `check` stop when a needed feature is off. They print the `cargo add honig -F ...` line that turns it on.

An adapter compiles whenever its feature is on. [Adapters](adapters.md) shows each adapter in use.
