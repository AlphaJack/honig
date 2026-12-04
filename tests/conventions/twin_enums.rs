//! No generated module declares two fieldless enums with the same variants: one set of labels is one enum. An enum
//! whose variants carry values may share names with another, as a type and its request twin do.

use std::collections::BTreeMap;
use std::path::Path;

/// Each `.rs` file that Honig generated: the modules of `tests/e2e/src` and of the shop's `src`.
fn generated(dir: &Path, found: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            generated(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            if text.starts_with("// @generated") {
                found.push((path.strip_prefix(super::root()).unwrap_or(&path).display().to_string(), text));
            }
        }
    }
}

/// Adds to `twins` each fieldless enum of `items` whose variants an earlier enum of the same module has, then looks in each
/// inline module.
fn twin_enums(file: &str, items: &[syn::Item], twins: &mut Vec<String>) {
    let mut seen: BTreeMap<Vec<String>, String> = BTreeMap::new();
    for item in items {
        if let syn::Item::Mod(m) = item
            && let Some((_, inner)) = &m.content
        {
            twin_enums(file, inner, twins);
        }
        let syn::Item::Enum(e) = item else { continue };
        if !e.variants.iter().all(|v| matches!(v.fields, syn::Fields::Unit)) {
            continue;
        }
        let mut variants: Vec<String> = e.variants.iter().map(|v| v.ident.to_string()).collect();
        variants.sort();
        if let Some(first) = seen.insert(variants, e.ident.to_string()) {
            twins.push(format!("{file}: `{first}` and `{}`", e.ident));
        }
    }
}

#[test]
fn no_generated_module_declares_two_fieldless_enums_with_the_same_variants() {
    let mut found = Vec::new();
    for dir in
        [super::root().join("tests").join("e2e").join("src"), super::root().join("examples").join("shop").join("src")]
    {
        generated(&dir, &mut found);
    }
    let mut twins = Vec::new();
    for (file, text) in &found {
        twin_enums(file, &syn::parse_file(text).unwrap().items, &mut twins);
    }
    assert!(!found.is_empty(), "no generated file found");
    assert!(twins.is_empty(), "one enum for one set of variants: {twins:#?}");
}
