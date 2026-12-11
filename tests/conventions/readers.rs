//! The runtime decodes JSON text with `serde_json::from_slice`, never `from_str`. Each reader compiles every
//! `Deserialize` it reaches once more, so a second reader for the same types doubles their code.

use syn::{
    ExprPath, ItemFn, ItemMod,
    spanned::Spanned,
    visit::{self, Visit},
};

use super::support::is_test;

/// The lines that decode JSON with the reader of `&str`.
#[derive(Default)]
struct StrReaders(Vec<usize>);

impl<'ast> Visit<'ast> for StrReaders {
    fn visit_expr_path(&mut self, expr: &'ast ExprPath) {
        let names: Vec<String> = expr.path.segments.iter().map(|s| s.ident.to_string()).collect();
        if let [.., owner, last] = names.as_slice()
            && last == "from_str"
            && (owner == "serde_json" || owner == "Deserializer")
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

fn str_readers(source: &str) -> Vec<usize> {
    let mut readers = StrReaders::default();
    readers.visit_file(&syn::parse_file(source).unwrap());
    readers.0
}

#[test]
fn the_runtime_decodes_json_with_one_reader() {
    let found: Vec<String> = super::support::all_sources()
        .into_iter()
        .filter(|(file, _)| file.starts_with("honig/src/") && !super::support::is_test_file(file))
        .flat_map(|(file, source)| str_readers(&source).into_iter().map(move |line| format!("{file}:{line}")))
        .collect();
    assert!(found.is_empty(), "JSON decoded with `from_str`, use `from_slice(text.as_bytes())`:\n{}", found.join("\n"));
}

#[test]
fn a_str_reader_is_found_outside_tests() {
    let source = "fn a(t: &str) {\n    let _: u8 = serde_json::from_str(t).unwrap();\n    \
                  serde_json::Deserializer::from_str(t);\n    http::HeaderValue::from_str(t);\n}\n\
                  #[cfg(test)]\nmod tests {\n    fn b() { serde_json::from_str::<u8>(\"1\"); }\n}\n";
    assert_eq!(str_readers(source), [2, 3]);
}
