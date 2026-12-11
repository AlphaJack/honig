//! A binding is named after its value (`sender`, `mismatches`, `invalid`), never with a judgment word. Generated
//! code counts: the tokens of a `quote!` are scanned like any other.

use proc_macro2::{Spacing, TokenStream, TokenTree};

/// Words that say what someone thinks of a value, not what it is.
const JUDGMENT: &[&str] = &["who", "bad", "good"];

/// Each line where a word of [`JUDGMENT`] is bound: after `let`, `mut`, `for` or `|`, or before a single `:`.
fn bound(tokens: TokenStream, found: &mut Vec<usize>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (i, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Group(group) => bound(group.stream(), found),
            TokenTree::Ident(ident) if JUDGMENT.contains(&ident.to_string().as_str()) => {
                let before = i.checked_sub(1).map(|b| trees[b].to_string());
                let binds = matches!(before.as_deref(), Some("let" | "mut" | "for" | "|"));
                let typed = matches!(trees.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Alone);
                if binds || typed {
                    found.push(ident.span().start().line);
                }
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// The lines of `source` that bind a judgment word.
fn judged(source: &str) -> Vec<usize> {
    let mut found = Vec::new();
    bound(source.parse().unwrap(), &mut found);
    found
}

#[test]
fn no_binding_is_named_with_a_judgment_word() {
    let found: Vec<String> = super::support::all_sources()
        .iter()
        .flat_map(|(file, source)| judged(source).into_iter().map(move |line| format!("{file}:{line}")))
        .collect();
    assert!(found.is_empty(), "name the binding after its value:\n{}", found.join("\n"));
}

#[test]
fn finds_an_argument_and_a_binding_inside_quote() {
    let source =
        "fn send(who: &str) {}\nfn emit() { quote!(for bad in x {}); }\nfn ok(sender: &str, x: good::Kind) {}\n";
    assert_eq!(judged(source), [1, 2]);
}
