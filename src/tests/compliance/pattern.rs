//! `pattern` (JSON Schema 2020-12 section 6.3.3): checked by Honig's `pattern` feature; one it cannot compile is an
//! error, and generation refuses the document.

use serde_json::{Value, json};

use super::doc;
use crate::emit::Options;
use crate::tests::common;

#[test]
fn a_pattern_that_does_not_compile_is_reported() {
    let (_, w) = common::build(
        &common::spec(
            "3.1.0",
            &json!({}),
            &json!({"schemas": {
                "Reversed": {"type": "string", "pattern": "[z-a]"},
                "Map": {"type": "object", "patternProperties": {"(unclosed": {"type": "string"}}},
                "Capitalized": {"type": "string", "pattern": "^\\p{Lu}[a-z]*$"}
            }}),
        ),
        &[],
    );
    assert!(w.iter().any(|m| m.starts_with("/components/schemas/Reversed/pattern:") && m.contains("[z-a]")), "{w:#?}");
    assert!(w.iter().any(|m| m.contains("/patternProperties/(unclosed:")), "{w:#?}");
    assert!(!w.iter().any(|m| m.contains("Capitalized")), "a Unicode property escape is valid ECMA-262: {w:#?}");
}

/// A type whose `pattern` does not compile would accept every value: generation refuses the document and points to it.
#[test]
fn a_pattern_that_does_not_compile_fails_generation() {
    let doc = |pattern: &str| {
        common::spec("3.1.0", &json!({}), &json!({"schemas": {"Code": {"type": "string", "pattern": pattern}}}))
    };
    let Err(d) = common::generate(&doc("[z-a]"), &[], &Options::default()) else {
        panic!("a pattern that does not compile must fail generation")
    };
    assert!(d.has_errors(), "{d:?}");
    assert!(
        d.iter().any(|e| e.pointer.as_str() == "/components/schemas/Code/pattern" && e.message.contains("[z-a]")),
        "{d:?}"
    );
    assert!(common::generate(&doc("^[A-Z]+$"), &[], &Options::default()).is_ok());
}

/// A pattern that only compiles without Unicode mode and reads another way there stops generation. The error points to
/// the part that differs.
#[test]
fn a_pattern_that_reads_another_way_without_unicode_mode_fails_generation() {
    let refused = [
        (r"\p{Print}+", r"`\p{Print}` is no property of ECMA-262, and without it `\p` is the letter `p`"),
        ("[a-zA-Z0-9]{1-20}", "`{1-20}` is no quantifier, and without it `{1-20}` is literal text"),
        (r"\A(\d+)\z", r"`\A` is no escape of ECMA-262, and without it `\A` is the letter `A`"),
        (r"\x{60}", r"`\x` is no escape of ECMA-262, and without it `\x` is the letter `x`"),
    ];
    let accepted = [r"^[a-z\-]+$", r"\p{L}{2,}\x41\u{1F600}\cA"];
    let schemas: serde_json::Map<String, Value> = refused
        .iter()
        .map(|(p, _)| *p)
        .chain(accepted)
        .enumerate()
        .map(|(i, p)| (format!("Code{i}"), json!({"type": "string", "pattern": p})))
        .collect();
    let Err(d) =
        common::generate(&common::spec("3.1.0", &json!({}), &json!({"schemas": schemas})), &[], &Options::default())
    else {
        panic!("the refused patterns must fail")
    };
    let errors: Vec<String> = d.iter().map(|e| format!("{} {}", e.pointer, e.message)).collect();
    let expected: Vec<String> = refused
        .iter()
        .enumerate()
        .map(|(i, (p, why))| {
            format!("/components/schemas/Code{i}/pattern pattern `{p}` reads another way without Unicode mode, the only mode that compiles it: {why}")
        })
        .collect();
    assert_eq!(errors, expected);
}

/// JSON Schema 2020-12 asks for Unicode mode. Every version follows the same rule.
#[test]
fn a_pattern_that_unicode_mode_refuses_fails_generation() {
    let generate = |version: &str, pattern: &str| {
        let schemas = json!({"schemas": {"Code": {"type": "string", "pattern": pattern}}});
        common::generate(&common::spec(version, &json!({}), &schemas), &[], &Options::default())
    };
    for version in ["3.0.3", "3.1.0", "3.2.0"] {
        for (pattern, plain) in [(r"^[\w\-\_\:]+$", r"^[\w\-_:]+$"), (r"^CVE\-\d+$", r"^CVE-\d+$")] {
            let Err(d) = generate(version, pattern) else { panic!("{version} must refuse `{pattern}`") };
            let errors: Vec<String> = d.iter().map(|e| format!("{} {}", e.pointer, e.message)).collect();
            assert_eq!(
                errors,
                [format!(
                    "/components/schemas/Code/pattern pattern `{pattern}` escapes a character that needs no escape. Write it as `{plain}`"
                )]
            );
            assert!(generate(version, plain).is_ok(), "{plain}");
        }
        for pattern in [r"\a", r"\p{Print}+", "[a-z]{1-20}", r"[^\000-\037]"] {
            assert!(generate(version, pattern).is_err(), "{version} must refuse `{pattern}`");
        }
        assert!(generate(version, r"^\p{L}+(?<!x)$").is_ok(), "{version}");
    }
}

/// 3.2 section 4.12.5 Style Values: "Combinations not represented in this table are
/// not permitted."
#[test]
fn a_style_outside_its_locations_is_an_error() {
    let param = |name: &str, at: &str, style: &str| json!({"name": name, "in": at, "style": style, "schema": {"type": "array", "items": {"type": "string"}}});
    let (_, w) = common::build(
        &doc(
            &json!({"/a/{p}": {"get": {
                "operationId": "a",
                "parameters": [
                    {"name": "p", "in": "path", "required": true, "style": "label", "schema": {"type": "string"}},
                    param("m", "query", "matrix"),
                    param("d", "header", "deepObject"),
                    param("f", "query", "form"),
                    param("c", "cookie", "cookie")
                ],
                "responses": {"204": {"description": "ok"}}
            }}}),
            &json!({}),
        ),
        &[],
    );
    let refused: Vec<&String> = w.iter().filter(|m| m.contains("is not allowed for `in:")).collect();
    assert_eq!(refused.len(), 2, "{w:#?}");
    assert!(
        refused
            .iter()
            .any(|m| m.contains("/parameters/1/style:") && m.contains("\"matrix\"") && m.contains("in: query"))
    );
    assert!(refused.iter().any(|m| m.contains("/parameters/2/style:") && m.contains("\"deepObject\"")));
}
