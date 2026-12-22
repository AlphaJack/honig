//! The runtime parses and writes JSON text only through `crate::json`. That picks the one engine: `serde_json`, or
//! `sonic-rs` with `simd`. A direct call elsewhere parses with an engine of its own: without SIMD, and with every
//! `Deserialize` it reaches compiled once more.

use syn::{
    ExprPath, ItemFn, ItemMod,
    spanned::Spanned,
    visit::{self, Visit},
};

use super::support::is_test;

/// The functions of an engine that parse or write text. `from_value` and `to_value` convert a `Value` and stay.
const TEXT: [&str; 8] =
    ["from_slice", "from_str", "from_reader", "to_vec", "to_string", "to_writer", "to_vec_pretty", "to_string_pretty"];

/// The lines that parse or write JSON text with an engine directly.
#[derive(Default)]
struct Engines(Vec<usize>);

impl<'ast> Visit<'ast> for Engines {
    fn visit_expr_path(&mut self, expr: &'ast ExprPath) {
        let names: Vec<String> = expr.path.segments.iter().map(|s| s.ident.to_string()).collect();
        if let [first, .., last] = names.as_slice()
            && (first == "serde_json" || first == "sonic_rs")
            && TEXT.contains(&last.as_str())
        {
            self.0.push(expr.span().start().line);
        }
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        if !is_test(&item.attrs) {
            visit::visit_item_fn(self, item);
        }
    }

    fn visit_item_mod(&mut self, item: &'ast ItemMod) {
        if !is_test(&item.attrs) {
            visit::visit_item_mod(self, item);
        }
    }
}

fn engines(source: &str) -> Vec<usize> {
    let mut found = Engines::default();
    found.visit_file(&syn::parse_file(source).unwrap());
    found.0
}

#[test]
fn the_runtime_parses_json_with_one_engine() {
    let found: Vec<String> = super::support::all_sources()
        .into_iter()
        .filter(|(file, _)| {
            file.starts_with("honig/src/")
                && !file.starts_with("honig/src/value/json")
                && !super::support::is_test_file(file)
        })
        .flat_map(|(file, source)| engines(&source).into_iter().map(move |line| format!("{file}:{line}")))
        .collect();
    assert!(
        found.is_empty(),
        "JSON text parsed or written outside `crate::value::json`, call it instead:\n{}",
        found.join("\n")
    );
}

#[test]
fn an_engine_call_is_found_outside_tests() {
    let source = "fn a(t: &str) {\n    let _: u8 = serde_json::from_slice(t.as_bytes()).unwrap();\n    \
                  serde_json::Deserializer::from_str(t);\n    sonic_rs::to_string(&1);\n    \
                  http::HeaderValue::from_str(t);\n    serde_json::from_value::<u8>(v);\n}\n\
                  #[cfg(test)]\nmod tests {\n    fn b() { serde_json::from_str::<u8>(\"1\"); }\n}\n";
    assert_eq!(engines(source), [2, 3, 4]);
}
