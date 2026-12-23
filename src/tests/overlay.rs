//! Overlays: the compliant sets of the Overlay Specification as version 1.2.0 and the worked examples of the 1.2 text
//! (`spec-*`). Each is in `tests/fixtures/overlay/<set>` as a description, an overlay and the description that it must
//! become. Also the generator that loads a description through one.

use crate::diag::Diagnostics;
use crate::parse::{Format, parse_str};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn apply(doc: &mut Value, overlay: &Value) -> Diagnostics {
    let mut d = Diagnostics::default();
    crate::overlay::apply(doc, overlay, "overlay.yaml", &mut d);
    d
}

#[test]
fn compliant_sets_give_their_output() {
    let root = super::common::fixtures().join("overlay");
    let mut sets: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).collect();
    sets.sort();
    assert!(!sets.is_empty(), "no set in {}", root.display());
    for set in sets {
        let (mut doc, _) = load(&set.join("openapi.yaml")).unwrap();
        let (overlay, _) = load(&set.join("overlay.yaml")).unwrap();
        let (output, _) = load(&set.join("output.yaml")).unwrap();
        let d = apply(&mut doc, &overlay);
        assert!(d.is_empty(), "{}: {d:?}", set.display());
        assert_eq!(doc, output, "{}", set.display());
    }
}

#[test]
fn copy_then_remove_moves_a_path_item() {
    let mut doc = json!({"paths": {"/items": {"get": {"summary": "list"}}, "/some-items": {}}});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "move", "version": "1"}, "actions": [
        {"target": "$.paths", "update": {"/new-items": {}}},
        {"target": "$.paths['/new-items']", "copy": "$.paths['/items']"},
        {"target": "$.paths['/items']", "remove": true}
    ]});
    assert!(apply(&mut doc, &overlay).is_empty());
    assert_eq!(doc, json!({"paths": {"/some-items": {}, "/new-items": {"get": {"summary": "list"}}}}));
}

#[test]
fn reusable_actions_take_their_reference_target() {
    let mut doc = json!({"paths": {"/a": {"get": {"responses": {}}}, "/b": {"delete": {"responses": {}}}}});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "reuse", "version": "1"},
    "components": {"actions": {"notFound": {"fields": {"update": {"404": {"description": "Not Found"}}}}}},
    "actions": [
        {"$ref": "#/components/actions/notFound", "target": "$.paths['/a'].get.responses"},
        {"$ref": "#/components/actions/notFound", "target": "$.paths['/b'].delete.responses"}
    ]});
    assert!(apply(&mut doc, &overlay).is_empty());
    let not_found = json!({"404": {"description": "Not Found"}});
    assert_eq!(doc["paths"]["/a"]["get"]["responses"], not_found);
    assert_eq!(doc["paths"]["/b"]["delete"]["responses"], not_found);
}

/// The learn.openapis.org overlay examples filter with `$.paths.*.*[?...]`. Under
/// RFC 9535 that tests the fields inside each operation. So it selects nothing.
/// The action does nothing (not an error) and says so. `$.paths.*[?...]` applies.
#[test]
fn a_target_that_selects_nothing_is_warned() {
    let doc = json!({"paths": {"/items": {"get": {"x-supports-filters": true, "responses": {}}}}});
    let overlay = |target: &str| {
        json!({"overlay": "1.2.0", "info": {"title": "filters", "version": "1"}, "actions": [
            {"target": target, "update": {"parameters": [{"name": "month", "in": "query", "schema": {"type": "integer"}}]}}
        ]})
    };
    let mut missed = doc.clone();
    let d = apply(&mut missed, &overlay("$.paths.*.*[?(@['x-supports-filters'] == true)]"));
    let out: Vec<String> = d.iter().map(|x| format!("{:?} {}: {}", x.level, x.location(), x.message)).collect();
    assert_eq!(
        out,
        ["Warning overlay.yaml#/actions/0/target: the target selects no nodes: the action does nothing. Fix `target` \
          or remove the action"]
    );
    assert_eq!(missed, doc);
    let mut hit = doc;
    assert!(apply(&mut hit, &overlay("$.paths.*[?(@['x-supports-filters'] == true)]")).is_empty());
    assert_eq!(hit["paths"]["/items"]["get"]["parameters"][0]["name"], "month");
}

/// RFC 9535 counts an invalid regex as no match: `!match(..)` would select every node and `remove` them all.
#[test]
fn an_invalid_regex_in_a_target_fails_and_changes_nothing() {
    let doc = json!({"tags": [{"name": "internal-1"}, {"name": "it's (new)"}, {"name": "orders"}]});
    let run = |action: Value| {
        let mut changed = doc.clone();
        let overlay = json!({"overlay": "1.2.0", "info": {"title": "t", "version": "1"}, "actions": [action]});
        let d = apply(&mut changed, &overlay);
        (changed, d.iter().map(|x| format!("{:?} {}: {}", x.level, x.location(), x.message)).collect::<Vec<_>>())
    };
    let error = "Error overlay.yaml#/actions/0: `internal(.*` is not a valid regex: unclosed group";
    for target in [
        "$.tags[?!match(@.name, 'internal(.*')]",
        "$.tags[?!search( @.name , \"internal(.*\" )]",
        "$.tags[?@['name'] == 'x, )' || !match('orders', 'internal(.*')]",
    ] {
        assert_eq!(run(json!({"target": target, "remove": true})), (doc.clone(), vec![error.to_owned()]), "{target}");
    }
    let copy = json!({"target": "$.tags[0]", "copy": "$.tags[?search(@.name, 'internal(.*')]"});
    assert_eq!(run(copy), (doc.clone(), vec![error.to_owned()]));

    // A `(` in a string that is no regex, and the escapes of both kinds of string.
    for (target, left) in [
        ("$.tags[?@.name == 'it\\'s (new)']", json!([{"name": "internal-1"}, {"name": "orders"}])),
        (r"$.tags[?match(@.name, 'it\'s \\(new\\)')]", json!([{"name": "internal-1"}, {"name": "orders"}])),
        (r#"$.tags[?search(@.name, "\\d|\"")]"#, json!([{"name": "it's (new)"}, {"name": "orders"}])),
    ] {
        assert_eq!(run(json!({"target": target, "remove": true})), (json!({"tags": left}), vec![]), "{target}");
    }
}

/// The MUSTs of the Overlay Object: at least one action, `info.title` and `info.version`. Also no `target` inside the
/// `fields` of a reusable action (the reference gives it).
#[test]
fn an_overlay_needs_actions_an_info_and_targets_from_references() {
    let errors = |overlay: &Value| -> Vec<String> {
        apply(&mut json!({"info": {}}), overlay).iter().map(|x| format!("{} {}", x.location(), x.message)).collect()
    };
    let empty = json!({"overlay": "1.2.0", "info": {"title": "t", "version": "1"}, "actions": []});
    assert_eq!(errors(&empty), ["overlay.yaml#/actions `actions` needs at least one action"]);
    let no_info = json!({"overlay": "1.2.0", "actions": [{"target": "$.info", "update": {"x": 1}}]});
    assert_eq!(
        errors(&no_info),
        [
            "overlay.yaml#/info/title an overlay needs `info.title`",
            "overlay.yaml#/info/version an overlay needs `info.version`"
        ]
    );
    let targeted = json!({"overlay": "1.2.0", "info": {"title": "t", "version": "1"},
        "components": {"actions": {"a": {"fields": {"target": "$.info", "update": {"x": 1}}}}},
        "actions": [{"$ref": "#/components/actions/a", "target": "$.info"}]});
    assert_eq!(
        errors(&targeted),
        ["overlay.yaml#/actions/0 a reusable action's `fields` cannot have a `target`: the reference supplies it"]
    );
}

/// Overlay 1.2: `extends` and `$self` identify whole documents.
#[test]
fn extends_and_self_name_whole_documents() {
    let overlay = |extends: &str, own: &str| {
        json!({"overlay": "1.2.0", "$self": own, "extends": extends, "info": {"title": "t", "version": "1"},
        "actions": [{"target": "$.info", "update": {"x-done": true}}]})
    };
    let mut doc = json!({"$self": "https://example.com/api/openapi", "info": {"title": "t", "version": "1"}});
    let messages = |doc: &mut Value, o: &Value| -> Vec<String> {
        apply(doc, o).iter().map(|x| format!("{:?} {}", x.level, x.location())).collect()
    };
    let ok = overlay("https://example.com/api/openapi", "https://example.com/overlays/public");
    assert_eq!(messages(&mut doc, &ok), Vec::<String>::new());
    assert_eq!(
        messages(&mut doc, &overlay("../api/openapi", "https://example.com/o#x")),
        ["Error overlay.yaml#/$self"]
    );
    assert_eq!(
        messages(&mut doc, &overlay("https://example.com/other#frag", "https://example.com/o")),
        ["Error overlay.yaml#/extends", "Warning overlay.yaml#/extends"]
    );
    // An overlay written for another description stops generation: its actions would apply to what it was not meant for.
    let mut mismatch = apply(&mut doc, &overlay("https://example.com/other", "https://example.com/o"));
    assert!(mismatch.refused(), "{mismatch:?}");
    assert!(!apply(&mut doc, &ok).refused());
}

#[test]
fn arrays_concatenate_from_1_1_and_take_one_entry_in_1_0() {
    let update = |version: &str| {
        let mut doc = json!({"tags": ["a"], "info": {"x": [1]}});
        let overlay = json!({"overlay": version, "info": {"title": "t", "version": "1"}, "actions": [
            {"target": "$.tags", "update": ["b", "c"]},
            {"target": "$.info", "update": {"x": [2]}},
            {"target": "$.tags[?@ == 'a']", "remove": true}
        ]});
        assert!(apply(&mut doc, &overlay).is_empty());
        doc
    };
    assert_eq!(update("1.1.0"), json!({"tags": ["b", "c"], "info": {"x": [1, 2]}}));
    assert_eq!(update("1.0.0"), json!({"tags": [["b", "c"]], "info": {"x": [1, 2]}}));
}

#[test]
fn a_broken_action_is_reported_and_the_rest_still_apply() {
    let mut doc = json!({"info": {"title": "t"}});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "t", "version": "1"}, "actions": [
        {"target": "$.info[", "update": {}},
        {"target": "$.info", "update": "a string into an object"},
        {"target": "$.info", "update": {"version": "2"}}
    ]});
    let d = apply(&mut doc, &overlay);
    let pointers: Vec<String> = d.iter().map(crate::diag::Diagnostic::location).collect();
    assert_eq!(pointers, ["overlay.yaml#/actions/0", "overlay.yaml#/actions/1"]);
    assert_eq!(doc, json!({"info": {"title": "t", "version": "2"}}));
}

#[test]
fn generation_reads_the_description_through_its_overlays() {
    let ok = json!({"get": {"responses": {"204": {"description": "ok"}}}});
    let doc = json!({"openapi": "3.1.0", "info": {"title": "t", "version": "1"},
        "paths": {"/products": ok, "/internal": ok}});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "public", "version": "1"}, "actions": [
        {"target": "$.paths['/internal']", "remove": true},
        {"target": "$.paths['/products'].get", "update": {"operationId": "listProducts"}},
    ]});
    let path = Path::new(super::common::Memory::DIR).join("public.overlay.json");
    let opts = crate::emit::Options { overlays: vec![path], ..Default::default() };
    let g = super::common::generate(&doc, &[("public.overlay.json", &overlay)], &opts).unwrap();
    assert!(g.diagnostics.is_empty(), "{:?}", g.diagnostics);
    assert_eq!(g.operations, 1);
    let ops = g.files.iter().find(|(p, _)| p == "operations.rs").map(|(_, t)| t.as_str()).unwrap();
    assert!(ops.contains("pub mod list_products"), "{ops}");
}

/// An overlay action that selects nothing fails `generate`: a `security` added to a path that was renamed would
/// leave the operation public.
#[test]
fn an_overlay_action_that_selects_nothing_fails_generation() {
    let doc = json!({"openapi": "3.1.0", "info": {"title": "t", "version": "1"},
        "paths": {"/a": {"get": {"operationId": "a", "responses": {"204": {"description": "ok"}}}}}});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "secure", "version": "1"}, "actions": [
        {"target": "$.paths['/b'].get", "update": {"security": [{"local": []}]}},
    ]});
    let path = Path::new(super::common::Memory::DIR).join("secure.overlay.json");
    let opts = crate::emit::Options { overlays: vec![path], ..Default::default() };
    let err = super::common::generate(&doc, &[("secure.overlay.json", &overlay)], &opts).unwrap_err();
    assert!(
        err.iter().any(|d| d.level == crate::diag::Level::Error && d.pointer.as_str().ends_with("/actions/0/target")),
        "{:#?}",
        err.0
    );
}

/// Every overlay of honig's fixtures, of the book and of these tests is version 1.2.0. The `spec-*` sets keep the
/// versions of the specification, and `arrays_concatenate_from_1_1_and_take_one_entry_in_1_0` tests the older ones.
#[test]
fn every_own_overlay_is_version_1_2() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sets = super::common::fixtures().join("overlay");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&sets)
        .unwrap()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with("spec-"))
        .map(|e| e.path().join("overlay.yaml"))
        .collect();
    files.extend([root.join("docs").join("book").join("src").join("project.md"), root.join(file!())]);
    let mut old = vec![];
    for file in files {
        for (i, line) in std::fs::read_to_string(&file).unwrap().lines().enumerate() {
            let version = line.trim_start().strip_prefix("overlay: ").or_else(|| line.split("\"overlay\": ").nth(1));
            let version = version.map(|v| v.trim_start_matches(['"', '\'']));
            // A version that is a variable is that of the version test.
            if version.is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()) && !v.starts_with("1.2.0")) {
                old.push(format!("{}:{}: {line}", file.display(), i + 1));
            }
        }
    }
    assert!(old.is_empty(), "{}", old.join("\n"));
}

/// The description in `path`.
fn load(path: &Path) -> Result<(Value, Format), crate::diag::Diagnostic> {
    parse_str(&crate::disk::read(path).unwrap()).map_err(|e| e.in_file(path))
}

/// A selector may select one node twice: it is removed once. A value that cannot merge says what it is and what the
/// target is.
#[test]
fn a_node_selected_twice_is_removed_once_and_a_mismatch_names_both_kinds() {
    let mut doc = json!({"tags": [{"name": "orders"}]});
    let info = json!({"title": "shop", "version": "1"});
    let twice = json!({"overlay": "1.2.0", "info": info, "actions": [{"target": "$.tags[0,0]", "remove": true}]});
    assert!(apply(&mut doc, &twice).is_empty());
    assert_eq!(doc, json!({"tags": []}));
    let mut doc = json!({"info": {"title": "Shop"}});
    let object =
        json!({"overlay": "1.2.0", "info": info, "actions": [{"target": "$.info.title", "update": {"text": "Shop"}}]});
    let d = apply(&mut doc, &object);
    assert!(d.iter().any(|x| x.message.contains("cannot merge an object into a primitive")), "{d:?}");
}

/// Returns where each warning of generating `doc` through `overlay` points.
fn warned_at(doc: &Value, overlay: &Value) -> Vec<String> {
    let path = Path::new(super::common::Memory::DIR).join("shop.overlay.json");
    let opts = crate::emit::Options { overlays: vec![path], ..Default::default() };
    let g = super::common::generate(doc, &[("shop.overlay.json", overlay)], &opts).unwrap();
    g.diagnostics.iter().map(crate::diag::Diagnostic::location).collect()
}

/// A parameter in the `Accept` header, which the generator ignores and warns about.
fn accept() -> Value {
    json!({"name": "Accept", "in": "header", "schema": {"type": "string"}})
}

/// A warning about a value that an `update` added points where the overlay writes it: in the action, or in the
/// reusable action that the action refers to when the action has no `update` of its own.
#[test]
fn a_warning_about_an_update_points_into_the_overlay() {
    let ok = json!({"get": {"responses": {"204": {"description": "ok"}}}});
    let doc = json!({"openapi": "3.1.0", "info": {"title": "shop", "version": "1"},
        "paths": {"/products": ok, "/orders": ok, "/invoices": ok}});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "accept", "version": "1"},
    "components": {"actions": {"accept": {"fields": {"update": {"parameters": [accept()]}}}}},
    "actions": [
        {"target": "$.paths['/products'].get", "update": {"parameters": [accept()]}},
        {"$ref": "#/components/actions/accept", "target": "$.paths['/orders'].get"},
        {"$ref": "#/components/actions/accept", "target": "$.paths['/invoices'].get", "update": {"parameters": [accept()]}},
    ]});
    let mut at = warned_at(&doc, &overlay);
    at.sort();
    let overlay = format!("{}/shop.overlay.json#", super::common::Memory::DIR);
    assert_eq!(
        at,
        [
            format!("{overlay}/actions/0/update/parameters/0"),
            format!("{overlay}/actions/2/update/parameters/0"),
            format!("{overlay}/components/actions/accept/fields/update/parameters/0"),
        ]
    );
}

/// A warning about an array item after a removed one points where the description writes the item, in each array
/// that the removal shortened.
#[test]
fn a_warning_after_a_removed_item_points_where_the_description_writes_it() {
    let internal = json!({"name": "internal", "in": "query", "schema": {"type": "boolean"}});
    let sku = json!({"name": "sku", "in": "query", "schema": {"type": "string"}});
    let limit = json!({"name": "limit", "in": "query", "schema": {"type": "integer"}});
    let get =
        |parameters: Value| json!({"get": {"parameters": parameters, "responses": {"204": {"description": "ok"}}}});
    let doc = json!({"openapi": "3.1.0", "info": {"title": "shop", "version": "1"}, "paths": {
        "/products": get(json!([internal, sku, accept()])),
        "/orders": get(json!([sku, limit, internal, accept()])),
    }});
    let overlay = json!({"overlay": "1.2.0", "info": {"title": "public", "version": "1"}, "actions": [
        {"target": "$.paths.*.get.parameters[?@.name == 'internal']", "remove": true},
    ]});
    let mut at = warned_at(&doc, &overlay);
    at.sort();
    assert_eq!(at, ["/paths/~1orders/get/parameters/3", "/paths/~1products/get/parameters/2"]);
}
