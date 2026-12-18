//! The generator looks up a schema keyword or a member of a description by `Keyword` or `Member`, never by a string: a
//! misspelled variant does not compile, a misspelled string finds nothing. A lookup is a method call such as `get` or
//! `remove`, a call of a `json` helper such as `array` or `join`, an index and a key of `json!`. Other strings with the
//! same text are values, such as `in: query`. The settings read `Cargo.toml`, whose keys are no keywords.

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

use super::support::{is_test, is_test_file, root, sources};

/// The methods whose first argument is the key that they look up.
const LOOKUP_METHODS: [&str; 7] = ["get", "get_mut", "remove", "shift_remove", "contains_key", "insert", "entry"];

/// The `json` helpers that look up a key, and `join`, which builds the pointer of one.
const LOOKUP_FNS: [&str; 6] = ["array", "members", "object", "string", "flag", "join"];

/// The text of every `Keyword` and `Member` variant, from the `names!` lists of `src/json/keyword.rs`.
fn names() -> Vec<String> {
    let text = std::fs::read_to_string(root().join("src").join("json").join("keyword.rs")).unwrap();
    text.lines()
        .filter_map(|l| l.trim().split_once(" = \""))
        .filter(|(variant, _)| variant.chars().all(|c| c.is_ascii_alphanumeric()))
        .filter_map(|(_, rest)| rest.strip_suffix("\","))
        .map(str::to_owned)
        .collect()
}

/// The lookups by string in one file, as `line: text`.
struct Lookups<'n> {
    names: &'n [String],
    found: Vec<String>,
}

impl Lookups<'_> {
    fn check(&mut self, e: &syn::Expr) {
        if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = e {
            self.literal(s, s.span().start().line);
        } else if let syn::Expr::Reference(r) = e {
            self.check(&r.expr);
        }
    }

    fn literal(&mut self, s: &syn::LitStr, line: usize) {
        if self.names.contains(&s.value()) {
            self.found.push(format!("{line}: \"{}\"", s.value()));
        }
    }

    /// A key of `json!`: a string before a `:` at any depth.
    fn json_keys(&mut self, tokens: TokenStream) {
        let mut tokens = tokens.into_iter().peekable();
        while let Some(token) = tokens.next() {
            let key = matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ':');
            match token {
                TokenTree::Group(group) => self.json_keys(group.stream()),
                TokenTree::Literal(literal) if key => {
                    if let Ok(s) = syn::parse_str::<syn::LitStr>(&literal.to_string()) {
                        self.literal(&s, literal.span().start().line);
                    }
                }
                TokenTree::Literal(_) | TokenTree::Ident(_) | TokenTree::Punct(_) => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Lookups<'_> {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if !is_test(&f.attrs) {
            visit::visit_item_fn(self, f);
        }
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if !is_test(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if LOOKUP_METHODS.contains(&call.method.to_string().as_str())
            && let Some(key) = call.args.first()
        {
            self.check(key);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = &*call.func
            && p.path.segments.last().is_some_and(|s| LOOKUP_FNS.contains(&s.ident.to_string().as_str()))
        {
            call.args.iter().for_each(|a| self.check(a));
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_index(&mut self, index: &'ast syn::ExprIndex) {
        self.check(&index.index);
        visit::visit_expr_index(self, index);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if m.path.segments.last().is_some_and(|s| s.ident == "json") {
            self.json_keys(m.tokens.clone());
        }
    }
}

#[test]
fn the_generator_looks_up_keywords_and_members_by_enum() {
    let names = names();
    assert!(names.iter().any(|n| n == "$ref"), "no names read from src/json/keyword.rs");
    let mut files = Vec::new();
    sources(&root().join("src"), &mut files);
    let mut by_string = vec![];
    for (file, text) in files.iter().filter(|(f, _)| !is_test_file(f) && !f.starts_with("src/settings")) {
        let mut lookups = Lookups { names: &names, found: vec![] };
        lookups.visit_file(&syn::parse_file(text).unwrap());
        by_string.extend(lookups.found.into_iter().map(|l| format!("{file}:{l}")));
    }
    assert!(
        by_string.is_empty(),
        "{} lookups by string: use `Keyword` or `Member` (src/json/keyword.rs):\n{}",
        by_string.len(),
        by_string.join("\n")
    );
}

/// The string literals in one file that spell a reference fragment, as `line: text`.
#[derive(Default)]
struct Fragments {
    found: Vec<String>,
}

impl Fragments {
    fn literal(&mut self, s: &syn::LitStr) {
        if s.value().starts_with("#/") {
            self.found.push(format!("{}: \"{}\"", s.span().start().line, s.value()));
        }
    }

    fn tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => {
                    if let Ok(s) = syn::parse_str::<syn::LitStr>(&literal.to_string()) {
                        self.literal(&syn::LitStr::new(&s.value(), literal.span()));
                    }
                }
                TokenTree::Ident(_) | TokenTree::Punct(_) => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Fragments {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if !is_test(&f.attrs) {
            visit::visit_item_fn(self, f);
        }
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if !is_test(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }

    fn visit_lit_str(&mut self, s: &'ast syn::LitStr) {
        self.literal(s);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.tokens(m.tokens.clone());
    }
}

#[test]
fn the_generator_builds_pointers_with_pointer() {
    let mut files = Vec::new();
    sources(&root().join("src"), &mut files);
    let mut fragments = vec![];
    for (file, text) in files.iter().filter(|(f, _)| !is_test_file(f)) {
        let mut found = Fragments::default();
        found.visit_file(&syn::parse_file(text).unwrap());
        fragments.extend(found.found.into_iter().map(|l| format!("{file}:{l}")));
    }
    assert!(
        fragments.is_empty(),
        "{} pointers built from text: use `Pointer` (src/json.rs):\n{}",
        fragments.len(),
        fragments.join("\n")
    );
}
