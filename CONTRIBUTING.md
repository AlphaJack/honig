# Contributing

## Principles

Honig turns an OpenAPI description into Rust that means exactly what the description says.

1. **Fail early, never silent.** Generation beats compilation, compilation beats run time. A description that the generator would read differently from its author fails `generate` with a pointer, one diagnostic per pointer.
2. **Types carry the rules.** A rule the compiler can enforce is a type. A rule only the run time can check is a check in generated code, not a comment.
3. **Spec first.** Follow OAS 3.2 and JSON Schema 2020-12. Where Honig is stricter, the book says so. A valid description never fails generation.
4. **One way to do one thing.** No second path beside the first, no flag that only hides a problem.
5. **Long-term design only.** No warning where a check is doable, no runtime check where a type is doable, no `pub` to quiet a lint.

## Code

- Examples and tests are production code: a warning sentence never replaces doing it right.
- Rustdoc explains an item and its traps. The book links to it and does not repeat it.

## Pull requests

- The description is one or two sentences: the problem and the change.
- A change comes with a test that fails on `main` and passes with it. A refactor leaves the generated code of every fixture unchanged.
- One commit off `main`.
