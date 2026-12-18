//! The generator as one JavaScript function: the text of a description in, the items of its module out.

use cargo_honig::__private::{self, RUNTIME_VERSION, generate_files, spans};

use proc_macro2::{TokenStream, TokenTree};

use serde_json::{Value, json};
use syn::{Item, Type};
use wasm_bindgen::prelude::wasm_bindgen;

/// Returns the module generated from `files`, a JSON object of file path to text.
///
/// It is the module that `cargo honig generate` writes for a crate with those files. `Cargo.toml` selects the
/// descriptions, the overlays and the other settings:
///
/// ```json
/// { "files": [{ "name", "code", "items": [{ "kind", "name", "line", "code" }] }], "output": "src/api",
///   "diagnostics": [{ "level", "pointer", "message", "place": { "file", "line", "column" } }], "operations": 0,
///   "types": 0, "settings": null }
/// ```
///
/// `files` is empty when a file or a setting has an error. A crate fresh from an example gets `settings`: its
/// `Cargo.toml` with the version and the features of the `honig` dependency that the module needs. In any other crate
/// the last diagnostic says why that dependency does not fit the module.
#[wasm_bindgen]
#[must_use]
pub fn generate(files: &str) -> String {
    let sources: Vec<(String, String)> = match serde_json::from_str::<serde_json::Map<String, Value>>(files) {
        Ok(map) => map.into_iter().map(|(k, v)| (k, v.as_str().unwrap_or_default().to_owned())).collect(),
        Err(e) => return json!({ "files": [], "diagnostics": [{ "level": "error", "pointer": "", "message": e.to_string() }] }).to_string(),
    };
    let blocking =
        honig_features(&sources).is_some_and(|f| f.iter().any(|f| f == "ureq") && !f.iter().any(|f| f == "reqwest"));
    let settings = sources.iter().find(|(name, _)| name == "Cargo.toml").map(|(_, s)| s.clone());
    let (files, items, diagnostics, operations, types, yours, output, settings) = match generate_files(&sources) {
        Ok((mut g, output, runtime)) => {
            let yours: serde_json::Map<String, Value> =
                g.scaffold.files(blocking).into_iter().map(|(name, code)| (name, Value::String(code))).collect();
            let yours = Value::Object(yours);
            let mut features = vec!["reqwest"];
            features.extend(g.runtime_features.iter().filter(|f| **f != "reqwest"));
            // The scaffold serves the WebSocket channels under axum: hyper hands off the upgraded connection.
            if features.contains(&"websocket") {
                features.push("hyper");
            }
            let settings = settings.and_then(|s| with_runtime(&s, RUNTIME_VERSION, &features));
            if settings.is_none() {
                g.diagnostics.0.extend(runtime);
            }
            let output = output.display().to_string();
            (g.files, g.items, g.diagnostics, g.operations, g.types, yours, output, settings)
        }
        Err(d) => (vec![], vec![], d, 0, 0, json!({}), String::new(), None),
    };
    let sources_of = described(&items, &sources);
    let files: Vec<Value> = files
        .iter()
        .map(|(name, code)| {
            let index: Vec<_> = items.iter().zip(&sources_of).filter(|(i, _)| &i.file == name).collect();
            file_json(name, code, &index)
        })
        .collect();
    let diagnostics: Vec<Value> = diagnostics
        .0
        .iter()
        .map(|d| {
            let place = d.place.as_ref().map(|p| json!({ "file": p.file, "line": p.line, "column": p.column }));
            json!({ "level": format!("{:?}", d.level).to_lowercase(), "pointer": d.location(), "message": d.message, "place": place })
        })
        .collect();
    json!({ "files": files, "diagnostics": diagnostics, "operations": operations, "types": types, "yours": yours, "output": output, "settings": settings })
        .to_string()
}

/// Returns where the schema or the operation of each of `items` is in the descriptions of `files`:
/// `{ "file", "line", "end" }` in the first description that has its whole pointer.
fn described(items: &[__private::Item], files: &[(String, String)]) -> Vec<Option<Value>> {
    let root = __private::Pointer::default();
    let pointers: Vec<&__private::Pointer> = items.iter().map(|i| i.pointer.as_ref().unwrap_or(&root)).collect();
    let mut found = vec![None; items.len()];
    for (name, text) in files.iter().filter(|(name, _)| name != "Cargo.toml") {
        for ((slot, pointer), span) in found.iter_mut().zip(&pointers).zip(spans(text, &pointers)) {
            if let (None, false, Some((line, end))) = (&slot, pointer.as_str().is_empty(), span) {
                *slot = Some(json!({ "file": name, "line": line, "end": end }));
            }
        }
    }
    found
}

/// Returns `settings` with `name` in the list `list` (`descriptions` or `overlays`) of its first module.
///
/// With `keep` it follows the others, else both lists are emptied first. Fails when `settings` does not parse or has
/// no module with a list of descriptions.
#[wasm_bindgen]
pub fn with_file(settings: &str, list: &str, name: &str, keep: bool) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = settings.parse().map_err(|e| format!("Cargo.toml: {e}"))?;
    let module =
        first_module(&mut doc).ok_or("Cargo.toml: no module under [package.metadata.honig] lists its descriptions")?;
    if !keep {
        for key in ["descriptions", "overlays"] {
            if let Some(files) = module.get_mut(key).and_then(toml_edit::Item::as_array_mut) {
                *files = toml_edit::Array::new();
            }
        }
    }
    let files = module.entry(list).or_insert(toml_edit::value(toml_edit::Array::new()));
    files.as_array_mut().ok_or_else(|| format!("Cargo.toml: {list} is not a list"))?.push(name);
    Ok(doc.to_string())
}

/// Returns `settings` without `name` in the `descriptions` and `overlays` of its first module. A `settings` that does
/// not parse or has no such module comes back as it is: the run reports it.
#[wasm_bindgen]
#[must_use]
pub fn without_file(settings: &str, name: &str) -> String {
    let Ok(mut doc) = settings.parse::<toml_edit::DocumentMut>() else {
        return settings.to_owned();
    };
    let Some(module) = first_module(&mut doc) else {
        return settings.to_owned();
    };
    for key in ["descriptions", "overlays"] {
        if let Some(files) = module.get_mut(key).and_then(toml_edit::Item::as_array_mut) {
            let before = files.len();
            files.retain(|file| file.as_str() != Some(name));
            // Each entry carries its own line break: the rest goes on one line.
            if files.len() < before {
                files.fmt();
            }
        }
    }
    doc.to_string()
}

/// The first module under `[package.metadata.honig]` with a list of descriptions.
fn first_module(doc: &mut toml_edit::DocumentMut) -> Option<&mut dyn toml_edit::TableLike> {
    doc["package"]["metadata"]["honig"]
        .as_table_like_mut()?
        .iter_mut()
        .find_map(|(_, module)| module.as_table_like_mut().filter(|t| t.contains_key("descriptions")))
}

/// Returns `settings` with the `honig` dependency at `version` with `features`, and `serde`, `serde_json` and, with
/// `hyper`, `hyper-util` when they are missing, when `honig` has neither yet: a crate fresh from an example. Else
/// `None`.
fn with_runtime(settings: &str, version: &str, features: &[&str]) -> Option<String> {
    let mut doc: toml_edit::DocumentMut = settings.parse().ok()?;
    let honig = doc["dependencies"]["honig"].as_inline_table_mut()?;
    let fresh = !honig.contains_key("version") && honig.get("features")?.as_array()?.is_empty();
    if !fresh {
        return None;
    }
    let mut filled = toml_edit::InlineTable::new();
    filled.insert("version", format!("={version}").into());
    filled.insert("features", features.iter().copied().collect::<toml_edit::Array>().into());
    *honig = filled;
    let deps = doc["dependencies"].as_table_like_mut()?;
    if !deps.contains_key("serde") {
        let mut serde = toml_edit::InlineTable::new();
        serde.insert("version", "1".into());
        serde.insert("features", std::iter::once("derive").collect::<toml_edit::Array>().into());
        deps.insert("serde", toml_edit::value(serde));
    }
    if !deps.contains_key("serde_json") {
        deps.insert("serde_json", toml_edit::value("1"));
    }
    if features.contains(&"hyper") && !deps.contains_key("hyper-util") {
        let mut util = toml_edit::InlineTable::new();
        util.insert("version", "0.1".into());
        util.insert("features", std::iter::once("tokio").collect::<toml_edit::Array>().into());
        deps.insert("hyper-util", toml_edit::value(util));
    }
    Some(doc.to_string())
}

/// The features of the `honig` dependency of `Cargo.toml`.
fn honig_features(files: &[(String, String)]) -> Option<Vec<String>> {
    let (_, settings) = files.iter().find(|(name, _)| name == "Cargo.toml")?;
    let doc: toml_edit::DocumentMut = settings.parse().ok()?;
    let list = doc.get("dependencies")?.get("honig")?.get("features")?.as_array()?;
    Some(list.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect())
}

/// Returns a generated file for the page: its name, its code, its items and the names it defines.
#[expect(clippy::disallowed_methods, reason = "reads a generated file back to index the names it defines")]
fn file_json(name: &str, code: &str, index: &[(&__private::Item, &Option<Value>)]) -> Value {
    let Ok(file) = syn::parse_file(code) else {
        return json!({ "name": name, "items": [], "definitions": [], "code": code });
    };
    let mut found = vec![];
    definitions(&file.items, "", &mut found);
    let items = items(code, index, &found);
    let found: Vec<Value> = found.iter().map(|(path, line)| json!({ "path": path, "line": line })).collect();
    json!({ "name": name, "items": items, "definitions": found, "code": code })
}

/// Adds each name that `items` define as its path inside the file and the line of the name, such as
/// `pokemon_list::Request` or `Client::pokemon_list`: the page finds a path that you search for with them.
fn definitions(items: &[Item], prefix: &str, out: &mut Vec<(String, usize)>) {
    for item in items {
        match item {
            Item::Struct(s) => add(out, prefix, &s.ident),
            Item::Enum(e) => add(out, prefix, &e.ident),
            Item::Type(t) => add(out, prefix, &t.ident),
            Item::Const(c) => add(out, prefix, &c.ident),
            Item::Static(s) => add(out, prefix, &s.ident),
            Item::Fn(f) => add(out, prefix, &f.sig.ident),
            Item::Macro(m) => {
                if let Some(ident) = after_keyword(m.mac.tokens.clone()) {
                    add(out, prefix, &ident);
                }
            }
            Item::Trait(t) => {
                add(out, prefix, &t.ident);
                let inner = format!("{prefix}{}::", t.ident);
                for i in &t.items {
                    match i {
                        syn::TraitItem::Fn(f) => add(out, &inner, &f.sig.ident),
                        syn::TraitItem::Type(t) => add(out, &inner, &t.ident),
                        syn::TraitItem::Const(_) | syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => {}
                    }
                }
            }
            Item::Impl(i) if i.trait_.is_none() => {
                let Type::Path(ty) = &*i.self_ty else { continue };
                let Some(last) = ty.path.segments.last() else { continue };
                let inner = format!("{prefix}{}::", last.ident);
                for i in &i.items {
                    match i {
                        syn::ImplItem::Fn(f) => add(out, &inner, &f.sig.ident),
                        syn::ImplItem::Const(c) => add(out, &inner, &c.ident),
                        syn::ImplItem::Type(_) | syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) | _ => {}
                    }
                }
            }
            Item::Mod(m) => {
                add(out, prefix, &m.ident);
                if let Some((_, content)) = &m.content {
                    definitions(content, &format!("{prefix}{}::", m.ident), out);
                }
            }
            Item::ExternCrate(_)
            | Item::ForeignMod(_)
            | Item::Impl(_)
            | Item::TraitAlias(_)
            | Item::Union(_)
            | Item::Use(_)
            | Item::Verbatim(_)
            | _ => {}
        }
    }
}

/// Adds `ident` under `prefix` to the definitions.
fn add(out: &mut Vec<(String, usize)>, prefix: &str, ident: &proc_macro2::Ident) {
    out.push((format!("{prefix}{ident}"), ident.span().start().line));
}

/// One item that the page lists, with the lines of its code.
struct Group<'a> {
    kind: &'static str,
    name: &'a str,
    /// Where its schema or operation is in a description: `{ "file", "line", "end" }`.
    source: Option<&'a Value>,
    /// The lines of the file, from 1. `None` as its end: up to the next item.
    line: usize,
    end: Option<usize>,
}

/// Returns the items that the page lists in a file printed as `code`: each type and operation of the generator's
/// `index`, then each other top-level name of `found` outside them as `other`, which ends where the next item starts.
fn items(code: &str, index: &[(&__private::Item, &Option<Value>)], found: &[(String, usize)]) -> Vec<Value> {
    let lines: Vec<&str> = code.lines().collect();
    let inside = |line: usize| index.iter().any(|(i, _)| (i.line..=i.end).contains(&line));
    let mut groups: Vec<Group<'_>> = index
        .iter()
        .map(|(i, source)| Group {
            kind: i.kind.as_str(),
            name: &i.name,
            source: source.as_ref(),
            line: i.line,
            end: Some(i.end),
        })
        .collect();
    groups.extend(
        found.iter().filter(|(path, line)| !path.contains("::") && !inside(*line)).map(|(path, line)| Group {
            kind: "other",
            name: path,
            source: None,
            line: *line,
            end: None,
        }),
    );
    groups.sort_by_key(|g| g.line);
    let starts: Vec<usize> = groups.iter().map(|g| g.line).collect();
    groups
        .iter()
        .zip(starts.iter().skip(1).map(|next| next - 1).chain([lines.len()]))
        .map(|(g, next)| {
            let text = lines.get(g.line - 1..g.end.unwrap_or(next)).unwrap_or_default().join("\n");
            json!({ "kind": g.kind, "name": g.name, "line": g.line, "code": text.trim_end(), "source": g.source })
        })
        .collect()
}

/// The identifier after the first `struct` or `enum` in `tokens`.
fn after_keyword(tokens: TokenStream) -> Option<proc_macro2::Ident> {
    let mut seen = false;
    for t in tokens {
        if let TokenTree::Ident(i) = t {
            if seen {
                return Some(i);
            }
            seen = i == "struct" || i == "enum";
        }
    }
    None
}

#[cfg(test)]
#[expect(clippy::disallowed_methods, reason = "the tests read the shop's description and build the page's crate")]
mod tests {
    use super::{honig_features, with_file, with_runtime, without_file};

    #[test]
    fn the_features_may_span_lines() {
        let settings = "[dependencies]\nhonig = { version = \"=1.2.3\", features = [\n    \"ureq\",\n] }\n";
        let features = honig_features(&[("Cargo.toml".to_owned(), settings.to_owned())]);
        assert_eq!(features, Some(vec!["ureq".to_owned()]));
    }

    /// A conflict between two merged descriptions points at the line of the second one.
    #[test]
    fn a_diagnostic_has_the_line_of_its_description() {
        let description = |ty: &str| {
            format!(
                "openapi: 3.2.0\ninfo:\n  title: Shop\n  version: '1'\npaths: {{}}\ncomponents:\n  schemas:\n    Price:\n      type: {ty}\n"
            )
        };
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"public.yaml\", \"billing.yaml\"]\n";
        let files = serde_json::json!({ "Cargo.toml": settings, "public.yaml": description("string"), "billing.yaml": description("integer") });
        let out: serde_json::Value = serde_json::from_str(&super::generate(&files.to_string())).unwrap();
        let diagnostic = &out["diagnostics"][0];
        assert_eq!(diagnostic["pointer"], "billing.yaml#/components/schemas/Price", "{out}");
        assert_eq!(diagnostic["place"], serde_json::json!({ "file": "billing.yaml", "line": 8, "column": null }));
    }

    /// A path that the page searches for, such as `ops::get_product::Request`, ends in one of these.
    #[test]
    fn a_file_lists_the_paths_it_defines() {
        let code = "pub mod get_product {\n    pub type Request<A> = ();\n}\nimpl Client {\n    pub fn get_product(&self) {}\n}\n";
        let file = super::file_json("operations.rs", code, &[]);
        let found: Vec<String> = file["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| format!("{} {}", d["path"].as_str().unwrap(), d["line"]))
            .collect();
        assert_eq!(found, ["get_product 1", "get_product::Request 2", "Client::get_product 5"]);
    }

    const SETTINGS: &str = "[dependencies]
honig = { features = [] }

[package.metadata.honig.api]
# Several descriptions merge into one API.
descriptions = [
    \"public.yaml\",
]
client = true
";

    /// A list over several lines, as you may write it, takes the new description and keeps its comment.
    #[test]
    fn a_description_joins_the_list_of_the_module() {
        let merged = with_file(SETTINGS, "descriptions", "billing.yaml", true).unwrap();
        assert!(merged.contains("# Several descriptions merge into one API.\n"), "{merged}");
        assert!(merged.contains("\"public.yaml\",") && merged.contains("\"billing.yaml\""), "{merged}");
        let alone = with_file(SETTINGS, "descriptions", "billing.yaml", false).unwrap();
        assert!(alone.contains("descriptions = [\"billing.yaml\"]"), "{alone}");
        assert!(with_file("[package]\n", "descriptions", "billing.yaml", true).is_err());
    }

    /// An overlay joins `overlays`, which the module may not have yet. A file that replaces the others empties both lists.
    #[test]
    fn an_overlay_joins_the_overlays_and_a_replacement_empties_them() {
        let patched = with_file(SETTINGS, "overlays", "fix.overlay.yaml", true).unwrap();
        assert!(patched.contains("overlays = [\"fix.overlay.yaml\"]"), "{patched}");
        assert!(patched.contains("\"public.yaml\","), "{patched}");
        let alone = with_file(&patched, "descriptions", "billing.yaml", false).unwrap();
        assert!(alone.contains("descriptions = [\"billing.yaml\"]") && alone.contains("overlays = []"), "{alone}");
    }

    /// A removed file leaves both lists, and the comment above them stays.
    #[test]
    fn a_removed_file_leaves_the_lists_of_the_module() {
        let patched = with_file(SETTINGS, "overlays", "fix.overlay.yaml", true).unwrap();
        let without = without_file(&without_file(&patched, "public.yaml"), "fix.overlay.yaml");
        assert!(without.contains("# Several descriptions merge into one API.\n"), "{without}");
        assert!(!without.contains("public.yaml") && !without.contains("fix.overlay.yaml"), "{without}");
        let merged = with_file(SETTINGS, "descriptions", "billing.yaml", true).unwrap();
        assert!(without_file(&merged, "public.yaml").contains("descriptions = [\"billing.yaml\"]"));
        assert_eq!(without_file("not toml [", "public.yaml"), "not toml [");
    }

    #[test]
    fn a_fresh_crate_gets_the_version_and_the_features() {
        let filled = with_runtime(SETTINGS, "1.2.3", &["server", "reqwest"]).unwrap();
        assert!(
            filled.contains("honig = { version = \"=1.2.3\", features = [\"server\", \"reqwest\"] }\n"),
            "{filled}"
        );
        assert_eq!(with_runtime(&filled, "1.2.4", &[]), None);
    }

    /// An API of the shop, `internal` or `public`, generated from a crate fresh from an example.
    fn shop(api: &str) -> serde_json::Value {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let description = std::fs::read_to_string(root.join(format!("../../examples/shop/{api}.yaml"))).unwrap();
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]\nclient = true\nserver = true\n\n\
                        [dependencies]\nhonig = { features = [] }\n";
        let files = serde_json::json!({ "Cargo.toml": settings, "openapi.yaml": description }).to_string();
        serde_json::from_str(&super::generate(&files)).unwrap()
    }

    /// Each type and operation knows its lines in the description: a click there opens it.
    #[test]
    fn an_item_has_the_lines_of_its_schema_or_operation() {
        let out = shop("public");
        let all: Vec<&serde_json::Value> =
            out["files"].as_array().unwrap().iter().flat_map(|f| f["items"].as_array().unwrap()).collect();
        let named = |kind: &str, name: &str| {
            all.iter().find(|i| i["kind"] == kind && i["name"] == name).unwrap()["source"].clone()
        };
        assert_eq!(named("union", "Product"), serde_json::json!({ "file": "openapi.yaml", "line": 373, "end": 381 }));
        assert_eq!(named("operation", "list_products")["line"], 11);
        assert_eq!(named("other", "Api"), serde_json::Value::Null);
    }

    /// A fresh crate of the page asks for the Honig of the workspace, the version that generated code pins.
    #[test]
    fn the_page_gets_the_version_of_the_workspace() {
        let workspace = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).unwrap();
        let version = workspace.lines().find_map(|line| line.strip_prefix("version = ")).unwrap().trim_matches('"');
        let settings = shop("internal")["settings"].as_str().unwrap().to_owned();
        assert!(
            settings.contains(&format!("honig = {{ version = \"={version}\", features = [\"reqwest\", ")),
            "{settings}"
        );
    }

    /// A type or an operation of an AsyncAPI description has the lines of its message or operation there.
    #[test]
    fn an_item_of_an_asyncapi_description_has_its_lines() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |name: &str| std::fs::read_to_string(root.join("../../examples/shop").join(name)).unwrap();
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"public.yaml\", \"support.yaml\"]\nclient = true\n\
                        server = true\n";
        let files = serde_json::json!({
            "Cargo.toml": settings, "public.yaml": read("public.yaml"), "support.yaml": read("support.yaml")
        });
        let out: serde_json::Value = serde_json::from_str(&super::generate(&files.to_string())).unwrap();
        let all: Vec<&serde_json::Value> =
            out["files"].as_array().unwrap().iter().flat_map(|f| f["items"].as_array().unwrap()).collect();
        let file = |name: &str| all.iter().find(|i| i["name"] == name).unwrap()["source"]["file"].clone();
        for name in ["Question", "Received", "Answer", "SupportClientMessage", "SupportServerMessage", "QuestionText"] {
            assert_eq!(file(name), "support.yaml", "{name}");
        }
    }

    fn scaffold_compiles(api: &str, out: &serde_json::Value) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = root.join("target").join(format!("scaffold-{api}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("src").join("api")).unwrap();
        for file in out["files"].as_array().unwrap() {
            let path = dir.join("src").join("api").join(file["name"].as_str().unwrap());
            std::fs::write(path, file["code"].as_str().unwrap()).unwrap();
        }
        for (name, code) in out["yours"].as_object().unwrap() {
            std::fs::write(dir.join("src").join(name), code.as_str().unwrap()).unwrap();
        }
        let settings = ("Cargo.toml".to_owned(), out["settings"].as_str().unwrap().to_owned());
        let features: Vec<String> = honig_features(&[settings]).unwrap().iter().map(|f| format!("{f:?}")).collect();
        let honig = root.join("../../honig").canonicalize().unwrap();
        let manifest = format!(
            "[package]\nname = \"scaffold\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n\
             honig = {{ path = {:?}, features = [{}] }}\n\
             axum = {{ version = \"0.8\", default-features = false, features = [\"http1\", \"tokio\"] }}\n\
             serde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n\
             hyper-util = {{ version = \"0.1\", features = [\"tokio\"] }}\n\
             tokio = {{ version = \"1\", features = [\"macros\", \"net\", \"rt-multi-thread\", \"signal\"] }}\n",
            honig.display().to_string(),
            features.join(", ")
        );
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        let check = std::process::Command::new(env!("CARGO"))
            .args(["check", "--quiet", "--manifest-path"])
            .arg(dir.join("Cargo.toml"))
            .env("CARGO_TARGET_DIR", root.join("../../target").join("scaffold"))
            .output()
            .unwrap();
        assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));
    }

    /// The code around the module comes from the generator: the server's state and checks, and a client call that
    /// casts a placeholder to the type of its `impl Into` and keeps only the success of an operation with failures.
    #[test]
    fn the_scaffold_of_the_shop_is_written_from_the_description() {
        let (internal, public) = (shop("internal"), shop("public"));
        let server = public["yours"]["server.rs"].as_str().unwrap();
        assert!(server.contains("struct MyApi {\n    db: Db,\n}"), "{server}");
        assert!(server.contains("async fn verify_session(\n        &self,\n        credential: &str,"), "{server}");
        let client = public["yours"]["client.rs"].as_str().unwrap();
        assert!(client.contains("ops::get_product::Params::new(todo!(\"product_id\") as i64)"), "{client}");
        let client = internal["yours"]["client.rs"].as_str().unwrap();
        assert!(client.contains(".into_result()?;"), "{client}");
        let server = internal["yours"]["server.rs"].as_str().unwrap();
        assert!(
            server.contains("fn error_response(rejection: &api::RejectedRequest) -> api::types::Error"),
            "{server}"
        );
        assert!(internal["yours"]["main.rs"].as_str().unwrap().contains("server::serve("));
    }

    /// The tabs of the page list each item of the shop's internal API under its kind, with each impl of the type. Each
    /// other top-level name owns the lines up to the next item, for the search.
    #[test]
    fn the_items_of_the_shop_have_their_kinds() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let description = std::fs::read_to_string(root.join("../../examples/shop/internal.yaml")).unwrap();
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]\n";
        let files = serde_json::json!({ "Cargo.toml": settings, "openapi.yaml": description }).to_string();
        let out: serde_json::Value = serde_json::from_str(&super::generate(&files)).unwrap();
        let mut found = std::collections::BTreeMap::new();
        for file in out["files"].as_array().unwrap() {
            for item in file["items"].as_array().unwrap() {
                let key = format!("{} {} {}", file["name"].as_str().unwrap(), item["kind"], item["name"]);
                found.insert(key, item["code"].as_str().unwrap().to_owned());
            }
        }
        for want in [
            r#"operations.rs "operation" "get_product""#,
            r#"types.rs "union" "Product""#,
            r#"types.rs "struct" "Jar""#,
            r#"types.rs "enum" "ProductEventEvent""#,
            r#"operations.rs "enum" "BearerScope""#,
            r#"server.rs "other" "Api""#,
        ] {
            assert!(found.contains_key(want), "no {want} in {:#?}", found.keys());
        }
        let product = &found[r#"types.rs "union" "Product""#];
        assert!(product.contains("impl From<Jar> for Product") && product.contains("impl Product {"), "{product}");
    }

    /// The files around the module for `paths` under a server at `/v1`, with a client and a server as asked.
    fn yours(paths: &serde_json::Value, client: bool, server: bool) -> serde_json::Map<String, serde_json::Value> {
        let description = serde_json::json!({"openapi": "3.2.0", "info": {"title": "Shop", "version": "1"},
            "servers": [{"url": "https://shop.example.com/v1/"}], "paths": paths});
        let settings = format!(
            "[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]\nclient = {client}\nserver = {server}\n\n\
             [dependencies]\nhonig = {{ features = [] }}\n"
        );
        let files = serde_json::json!({ "Cargo.toml": settings, "openapi.yaml": description.to_string() }).to_string();
        let out: serde_json::Value = serde_json::from_str(&super::generate(&files)).unwrap();
        out["yours"].as_object().unwrap().clone()
    }

    /// The files around the module say where the server is, call the first operation that needs no argument, cast a
    /// placeholder for bytes, lead each group of the server with one doc, and keep `mod` items together.
    #[test]
    fn the_scaffold_follows_the_description() {
        let ok = serde_json::json!({"204": {"description": "Done."}});
        let paths = serde_json::json!({
            "/products/{productId}": {"get": {"operationId": "getProduct", "responses": ok,
                "parameters": [{"name": "productId", "in": "path", "required": true, "schema": {"type": "integer"}}]}},
            "/products": {"get": {"operationId": "listProducts", "responses": ok,
                "parameters": [{"name": "limit", "in": "query", "schema": {"type": "integer"}}]}},
            "/images": {"put": {"operationId": "uploadImage", "responses": ok,
                "requestBody": {"required": true, "content": {"application/octet-stream": {}}}}},
            "/orders": {"post": {"operationId": "createOrder", "responses": ok,
                "requestBody": {"required": true, "content": {"application/json": {"schema": {"type": "object"}}}}}},
        });
        let both = yours(&paths, true, true);
        let text = |name: &str| both[name].as_str().unwrap().to_owned();
        assert!(text("main.rs").starts_with("mod api;\nmod client;\nmod server;\n\n/// `cargo run -- serve`"));
        let server = text("server.rs");
        assert!(server.contains("println!(\"serving on http://{addr}/v1\");"), "{server}");
        assert_eq!(server.matches("/// One method per operation").count(), 1, "{server}");
        assert!(server.contains("operation's response.\n    async fn get_product("), "{server}");
        assert!(!server.contains("error_response"), "{server}");
        assert!(server.contains("    db: Db,\n}\n\nstruct Db;"), "a blank line between items: {server}");
        let client = text("client.rs");
        assert!(client.contains("format!(\"http://{addr}/v1\")"), "{client}");
        assert!(client.contains("ops::list_products::Params::new()"), "{client}");
        let only = |op: &str| yours(&serde_json::json!({op: paths[op]}), true, false);
        assert_eq!(only("/images").keys().collect::<Vec<_>>(), ["main.rs", "client.rs"]);
        let upload = only("/images")["client.rs"].as_str().unwrap().to_owned();
        assert!(upload.contains("Params::new(todo!(\"body\") as Vec<u8>)"), "{upload}");
        let order = only("/orders")["client.rs"].as_str().unwrap().to_owned();
        assert!(order.contains("Params::new(todo!(\"body\"))"), "{order}");
        let none = yours(&serde_json::json!({}), false, true)["server.rs"].as_str().unwrap().to_owned();
        assert!(none.contains("impl api::Api for MyApi {}"), "{none}");
    }

    mod slow {
        use super::*;

        /// The crate that the page builds for each API of the shop compiles: the module and the code around it. The
        /// example operation of the public API takes a parameter, the one of the internal API none.
        #[test]
        fn the_scaffold_of_the_shop_compiles() {
            for api in ["internal", "public"] {
                scaffold_compiles(api, &shop(api));
            }
        }

        /// The example of the public API with its support chat: an AsyncAPI channel beside the OpenAPI description. The
        /// page turns on `websocket`, and the crate compiles.
        #[test]
        fn the_scaffold_of_the_support_chat_compiles() {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
            let read = |name: &str| std::fs::read_to_string(root.join("../../examples/shop").join(name)).unwrap();
            let settings = "[package.metadata.honig.api]\ndescriptions = [\"public.yaml\", \"support.yaml\"]\nclient = true\n\
                                server = true\n\n[dependencies]\nhonig = { features = [] }\n";
            let files = serde_json::json!({
                "Cargo.toml": settings, "public.yaml": read("public.yaml"), "support.yaml": read("support.yaml")
            });
            let out: serde_json::Value = serde_json::from_str(&crate::generate(&files.to_string())).unwrap();
            let errors: Vec<&serde_json::Value> =
                out["diagnostics"].as_array().unwrap().iter().filter(|d| d["level"] == "error").collect();
            assert!(errors.is_empty(), "{errors:#?}");
            assert!(out["settings"].as_str().unwrap().contains("\"websocket\""), "{}", out["settings"]);
            scaffold_compiles("support", &out);
        }
    }
}
