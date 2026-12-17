//! No generated module declares two fieldless enums with the same variants: one set of labels is one enum. An enum
//! whose variants carry values may share names with another, as a type and its request copy do.

use std::collections::BTreeMap;

/// Adds to `duplicates` each fieldless enum of `items` whose variants an earlier enum of the same module has, then looks in each
/// inline module.
fn duplicate_enums(file: &str, items: &[syn::Item], duplicates: &mut Vec<String>) {
    let mut seen: BTreeMap<Vec<String>, String> = BTreeMap::new();
    for item in items {
        if let syn::Item::Mod(m) = item
            && let Some((_, inner)) = &m.content
        {
            duplicate_enums(file, inner, duplicates);
        }
        let syn::Item::Enum(e) = item else { continue };
        if !e.variants.iter().all(|v| matches!(v.fields, syn::Fields::Unit)) {
            continue;
        }
        let mut variants: Vec<String> = e.variants.iter().map(|v| v.ident.to_string()).collect();
        variants.sort();
        if let Some(first) = seen.insert(variants, e.ident.to_string()) {
            duplicates.push(format!("{file}: `{first}` and `{}`", e.ident));
        }
    }
}

#[test]
fn no_generated_module_declares_two_fieldless_enums_with_the_same_variants() {
    let found = super::support::generated_sources();
    let mut duplicates = Vec::new();
    for (file, text) in &found {
        duplicate_enums(file, &syn::parse_file(text).unwrap().items, &mut duplicates);
    }
    assert!(!found.is_empty(), "no generated file found");
    assert!(duplicates.is_empty(), "one enum for one set of variants: {duplicates:#?}");
}
