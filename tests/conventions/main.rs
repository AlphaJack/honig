//! The code conventions in CONTRIBUTING that a test can check. They are parsed from the sources with `syn` in one
//! binary.

#![expect(clippy::disallowed_methods, reason = "parses the sources")]

mod ascii;
mod benches;
mod bindings;
mod book;
mod bool_args;
mod duplicate_enums;
mod duplicates;
mod errors;
mod expects;
mod imports;
mod keywords;
mod literals;
mod names;
mod paths;
mod question_marks;
mod readers;
mod scaling;
mod sizes;
mod statuses;
mod string_code;
mod support;
mod swaps;
mod systems;
