# Contributing

## Setup

```sh
# to test the browser client
rustup target add wasm32-unknown-unknown
cargo binstall cargo-nextest cargo-deny cargo-hack cargo-acyclic mdbook mdbook-mermaid
# to build the book: writes the two scripts of its diagrams
mdbook-mermaid install docs/book
# for cargo-acyclic
rustup component add rust-analyzer
```

## Checks

Run these before pushing:

```sh
cargo fmt --all
CARGO_BUILD_WARNINGS=deny cargo clippy --workspace --all-targets
cargo nextest run --workspace --run-ignored all
cargo acyclic
CARGO_BUILD_WARNINGS=deny cargo hack clippy -p honig --each-feature --all-targets
cargo hack nextest run -p honig --each-feature
```

## Design

Honig turns an OpenAPI description into Rust that means exactly what the description says.

1. **Fail early, never silent.** Generation beats compilation, compilation beats run time. A description that the generator would read differently from its author fails `generate` with a pointer. A schema that accepts no value fails generation.
2. **Types carry the rules.** A rule the compiler can enforce is a type. A rule only the run time can check is a check in generated code, not a comment.
3. **Spec first.** Follow OAS 3.2 and JSON Schema 2020-12. Where Honig is stricter, the book says so. A valid description never fails generation: Honig warns where it cannot follow it.
4. **One way to do one thing.** No second path beside the first, no flag that only hides a problem.
5. **Long-term design only.** No warning where a check is doable, no runtime check where a type is doable, no `pub` or `#[allow]` to quiet a lint.

One diagnostic per pointer: never "and N more places".

## Writing

- A comment says what the code does now. It does not restate the line, tell its history or carry a number that goes stale.
- Say what code does: "refers to", "stores", "decodes", "accepts". Not "name", "hold", "read" or "take".
- Examples and tests are production code: a warning sentence never replaces doing it right.
- Rustdoc explains an item and its traps. The book links to it and does not repeat it.
- Examples use products and business. Code, comments, fixtures and docs mention no third party.

## Pull requests

The title is a conventional commit such as `feat(generator): add typed links`. Its subject starts with an imperative verb. [pr-title.yml](.github/workflows/pr-title.yml) checks it.

| Type | Usage |
| --- | --- |
| `feat` | something users can do that they could not before |
| `fix` | a bug users hit |
| `perf` | the same behaviour but faster or smaller |
| `refactor`, `docs`, `test`, `chore` | anything users do not notice |

| Scope | Usage |
| --- | --- |
| `cli` | the command users run |
| `generator` | the generator and the code it writes |
| `runtime` | the dependency crate |

The scope is optional. A `!` after it marks a breaking change. The description then needs `BREAKING CHANGE: <what users must do>`.

The body is one or two sentences: the problem and the change. A pull request is one commit off `main` unless it builds on a breaking one. A change comes with a test that fails on `main` and passes with it. A refactor shows instead that the generated code of every fixture is unchanged. A change to workflows only is a `chore`.
