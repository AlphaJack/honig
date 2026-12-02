//! Examples use products and business, never pets or planets, and no file names a vendor. A list finds only the
//! words in it: review covers the rest. The verbatim fixtures of the OpenAPI Initiative are left out.

use std::process::Command;

use super::root;

/// Words of a toy domain.
const TOY: &[&str] = &["pet", "pets", "petstore", "planet", "planets", "kitten", "puppy"];
/// Names of vendors.
const VENDORS: &[&str] = &["stripe", "twilio", "shopify", "paypal", "salesforce"];

/// The `file:line word` of each word of `words` in `text`, matched whole and in any case.
fn hits(file: &str, text: &str, words: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        for word in line.split(|c: char| !c.is_ascii_alphanumeric()) {
            if words.contains(&word.to_ascii_lowercase().as_str()) {
                found.push(format!("{file}:{} {word}", i + 1));
            }
        }
    }
    found
}

#[test]
fn no_toy_domain_or_vendor_name() {
    let listed = Command::new("git").arg("ls-files").current_dir(root()).output().unwrap();
    let files = String::from_utf8(listed.stdout).unwrap();
    let mut found = Vec::new();
    let own = "tests/conventions/domains.rs";
    for file in files.lines().filter(|f| !f.starts_with("tests/fixtures/oai-") && *f != own) {
        let Ok(text) = std::fs::read_to_string(root().join(file)) else { continue };
        found.extend(hits(file, &text, TOY));
        found.extend(hits(file, &text, VENDORS));
    }
    assert!(found.is_empty(), "use products and business, and no vendor: {found:#?}");
}

#[test]
fn finds_a_pet_in_a_fixture() {
    let fixture = "components:\n  schemas:\n    Pet: {type: object}\n";
    assert_eq!(hits("shop.yaml", fixture, TOY), ["shop.yaml:3 Pet"]);
}
