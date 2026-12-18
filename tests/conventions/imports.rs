//! A runtime item is imported once and then used by its short name: `use honig::http::StatusCode;` then
//! `StatusCode::NOT_MODIFIED`. Generated code keeps `::honig::` paths, and `quote!` bodies are tokens that this check
//! does not parse.

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

/// The lines that write a runtime item by its full path.
#[derive(Default)]
struct FullPaths(Vec<usize>);

/// Whether `path` reaches into the runtime with no leading `::`, through a module: `honig::http::StatusCode`.
fn reaches_in(path: &syn::Path) -> bool {
    path.leading_colon.is_none() && path.segments.len() > 2 && path.segments.first().is_some_and(|s| s.ident == "honig")
}

impl<'ast> Visit<'ast> for FullPaths {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if reaches_in(path) {
            self.0.push(path.segments.first().map_or(0, |s| s.ident.span().start().line));
        }
        visit::visit_path(self, path);
    }
}

#[test]
fn a_runtime_item_is_imported_once() {
    let mut sources = super::support::all_sources();
    super::support::sources(&super::support::root().join("examples"), &mut sources);
    let mut found = Vec::new();
    for (file, text) in sources {
        let mut paths = FullPaths::default();
        paths.visit_file(&syn::parse_file(&text).unwrap());
        found.extend(paths.0.into_iter().map(|line| format!("{file}:{line}")));
    }
    found.sort();
    assert!(found.is_empty(), "a full `honig::` path, to import with `use` once per file:\n{}", found.join("\n"));
}

/// The lines of a generated file with a string that names an item of `__private` by its full path, as an attribute
/// such as `deserialize_with = "::honig::__private::not_null"` does.
#[derive(Default)]
struct FullStringPaths(Vec<usize>);

impl FullStringPaths {
    fn tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => {
                    if syn::parse_str::<syn::LitStr>(&literal.to_string())
                        .is_ok_and(|s| s.value().contains("::honig::__private::"))
                    {
                        self.0.push(literal.span().start().line);
                    }
                }
                TokenTree::Ident(_) | TokenTree::Punct(_) => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for FullStringPaths {
    fn visit_attribute(&mut self, a: &'ast syn::Attribute) {
        if let syn::Meta::List(list) = &a.meta {
            self.tokens(list.tokens.clone());
        }
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.tokens(m.tokens.clone());
    }
}

#[test]
fn a_generated_string_names_a_private_item_by_its_short_path() {
    let mut found = Vec::new();
    for (file, text) in super::support::generated_sources() {
        let mut paths = FullStringPaths::default();
        paths.visit_file(&syn::parse_file(&text).unwrap());
        found.extend(paths.0.into_iter().map(|line| format!("{file}:{line}")));
    }
    assert!(found.is_empty(), "{} strings with a full `::honig::__private::` path:\n{}", found.len(), found.join("\n"));
}

#[test]
fn only_a_path_through_a_runtime_module_counts() {
    let path = |text: &str| syn::parse_str::<syn::Path>(text).unwrap();
    assert!(reaches_in(&path("honig::http::StatusCode")));
    assert!(!reaches_in(&path("::honig::http::StatusCode")) && !reaches_in(&path("honig::Decimal")));
}
