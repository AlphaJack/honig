//! The reference pages of the book under `docs/book/src/generated` come from the code. So they cannot drift from it.
//! A stale page is rewritten and the test fails. Commit the new page.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use toml_edit::DocumentMut;

#[test]
fn generated_pages_are_fresh() {
    let out = out_dir();
    let stale: Vec<&str> = pages()
        .unwrap()
        .into_iter()
        .map(|(name, from, text)| (name, with_source(name, &from, text)))
        .filter(|(name, text)| read(&out.join(name)).ok().as_ref() != Some(text))
        .map(|(name, text)| {
            fs::write(out.join(name), text).unwrap();
            name
        })
        .collect();
    assert!(stale.is_empty(), "rewrote stale pages in docs/book/src/generated: {stale:?}");
}

/// `page` with each table cell as one phrase.
///
/// A cell has no period at its end, and a later sentence follows a `;`. Rustdoc that a page copies is in sentences.
fn tidy_tables(page: &str) -> String {
    let lines: Vec<&str> = page.lines().collect();
    let separator = |l: &str| l.starts_with('|') && l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
    let tidied: Vec<String> = (lines.iter().enumerate())
        .map(|(i, l)| {
            let header = lines.get(i + 1).is_some_and(|next| separator(next));
            if !l.starts_with('|') || header || separator(l) {
                return (*l).to_owned();
            }
            let cells = split_cells(l);
            let inner = &cells[1..cells.len() - 1];
            format!("|{}|", inner.iter().map(|c| tidy_cell(c)).collect::<Vec<_>>().join("|"))
        })
        .collect();
    tidied.join("\n") + if page.ends_with('\n') { "\n" } else { "" }
}

/// The cells of a table row, split at each `|` outside code and not escaped.
fn split_cells(row: &str) -> Vec<String> {
    let (mut cells, mut cell, mut code, mut escaped) = (vec![], String::new(), false, false);
    for c in row.chars() {
        match c {
            '|' if !code && !escaped => cells.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
        code ^= c == '`' && !escaped;
        escaped = c == '\\' && !escaped;
    }
    cells.push(cell);
    cells
}

/// One cell as a phrase.
///
/// Its last period goes, and each `. ` outside code becomes `; ` with the next word in lowercase unless it is a name,
/// such as `UTF-8`.
fn tidy_cell(cell: &str) -> String {
    let text = cell.trim();
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut code) = (String::new(), false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        code ^= c == '`';
        if c == '.' && !code && i + 1 == chars.len() {
            break;
        }
        if c == '.' && !code && chars.get(i + 1) == Some(&' ') {
            out.push_str("; ");
            let name = chars[i + 2..].iter().take_while(|c| c.is_alphanumeric()).skip(1).any(|c| !c.is_lowercase());
            if let Some(first) = chars.get(i + 2).filter(|c| c.is_alphabetic() && !name) {
                out.extend(first.to_lowercase());
                i += 1;
            }
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    if text.is_empty() { cell.to_owned() } else { format!(" {out} ") }
}

/// A Markdown page starts with where it comes from, so an edit goes to the source. A text page goes into a code
/// block as it is.
fn with_source(name: &str, from: &Path, text: String) -> String {
    if !Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("md")) {
        return text;
    }
    let from = from.strip_prefix(super::root()).unwrap_or(from);
    let from: Vec<String> = from.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    format!(
        "<!-- Generated from {} by src/tests/docs_pages.rs. Edit the source, not this file. -->\n\n{}",
        from.join("/"),
        tidy_tables(&text)
    )
}

fn out_dir() -> PathBuf {
    super::root().join("docs").join("book").join("src").join("generated")
}

/// Each page's file name and text:
///
/// - `cli-help.txt`, `cli-help-init.txt`, `cli-help-generate.txt`, `cli-help-validate.txt`: the `--help` of `cargo honig`
///   and of each command
/// - `server-options.md`: the rustdoc of the `Server` builder of Honig with one section per method
/// - `features.md`: the cargo features of Honig from the `##` comments of its `Cargo.toml`
/// - `server-steps.md`, `ranges.md`: the module docs of the server and of its range requests
/// - `reconnect.md`: the rustdoc of `ItemStream::reconnecting`
/// - `errors.md`: the variants of `ClientError` with their rustdoc
/// - `settings.md`: every setting of a module from `SETTINGS`
/// - `formats.md`: the Rust type of each string format as the generator picks it, and what that type accepts
/// - `module-files.md`: the files of a generated module from `emit::rust::FILES`
/// - `granted.md`, `operation-layer.md`: the rustdoc of `Granted` and of `Server::operation_layer`
/// - `upgrade-v20.md`, `upgrade-v30.md`, `upgrade-v31.md`, `upgrade-any.md`: the module docs of the upgrade passes
fn pages() -> Result<Vec<(&'static str, PathBuf, String)>> {
    let root = super::root();
    let src = root.join("honig").join("src");
    let (service_rs, range_rs, reconnect_rs) = (
        src.join("server").join("service.rs"),
        src.join("server").join("range.rs"),
        src.join("client").join("reconnect.rs"),
    );
    let error_rs = src.join("error.rs");
    let cli_rs = root.join("src").join("cli.rs");
    let auth_rs = src.join("server").join("auth.rs");
    let formats_rs = src.join("formats.rs");
    let runtime_toml = root.join("honig").join("Cargo.toml");
    let upgrade = root.join("src").join("upgrade");
    let (v20, v30, v31, any) = (
        upgrade.join("v20_to_v30.rs"),
        upgrade.join("v30_to_v31.rs"),
        upgrade.join("v31_to_v32.rs"),
        root.join("src").join("upgrade.rs"),
    );
    // The shop's public module has every file but `channels.rs`: its chat sends JSON. The labels of the e2e crate are
    // text and binary.
    let public = root.join("examples").join("shop").join("src").join("api").join("public");
    let labels = root.join("tests").join("e2e").join("src").join("asyncapi_shelf_labels").join("api");
    let service = read(&service_rs)?;
    // Layers and Adapters show the methods that have a page of their own.
    let server = methods_page(
        &service,
        "pub struct Server",
        "impl<O: Operations, L> Server<O, L> {",
        &["operation_layer", "into_service"],
    )?;
    let runtime = read(&runtime_toml)?;
    let reconnect = read(&reconnect_rs)?;
    let error = read(&error_rs)?;
    let auth = read(&auth_rs)?;
    Ok(vec![
        ("cli-help.txt", cli_rs.clone(), crate::cli::usage(None)),
        ("cli-help-init.txt", cli_rs.clone(), crate::cli::usage(Some("init"))),
        ("cli-help-generate.txt", cli_rs.clone(), crate::cli::usage(Some("generate"))),
        ("cli-help-validate.txt", cli_rs, crate::cli::usage(Some("validate"))),
        ("server-options.md", service_rs.clone(), plain_links(&server)),
        ("features.md", runtime_toml, features_page(&runtime, turned_on)?),
        ("server-steps.md", service_rs.clone(), plain_links(&module_docs(&service))),
        ("ranges.md", range_rs.clone(), plain_links(&module_docs(&read(&range_rs)?))),
        ("reconnect.md", reconnect_rs, plain_links(&item_docs(&reconnect, "    pub fn reconnecting")?)),
        ("errors.md", error_rs, plain_links(&variants_page(&error, "pub enum ClientError")?)),
        ("formats.md", formats_rs.clone(), plain_links(&formats_page(&read(&formats_rs)?))),
        ("settings.md", root.join("src").join("settings.rs"), settings_page()),
        ("granted.md", auth_rs, plain_links(&item_docs(&auth, "pub struct Granted")?)),
        ("operation-layer.md", service_rs, plain_links(&item_docs(&service, "    pub fn operation_layer")?)),
        ("upgrade-v20.md", v20.clone(), module_docs(&read(&v20)?)),
        ("upgrade-v30.md", v30.clone(), module_docs(&read(&v30)?)),
        ("upgrade-v31.md", v31.clone(), module_docs(&read(&v31)?)),
        ("upgrade-any.md", any.clone(), module_docs(&read(&any)?)),
        ("module-files.md", root.join("src").join("emit").join("rust.rs"), module_files_page(&[&public, &labels])?),
    ])
}

/// The `//!` docs at the top of `source`. The `// @generated` line of a generated file comes before them.
fn module_docs(source: &str) -> String {
    let lines: Vec<&str> =
        source.lines().skip_while(|l| l.starts_with("// ")).map_while(|l| doc_text(l, "//!")).collect();
    lines.join("\n") + "\n"
}

/// The `///` docs of the item whose line starts with `item`. Attributes between the docs and the item are skipped.
fn item_docs(source: &str, item: &str) -> Result<String> {
    let lines: Vec<&str> = source.lines().collect();
    let at = lines.iter().position(|l| l.starts_with(item)).with_context(|| format!("no `{item}`"))?;
    Ok(docs_before(&lines, at).join("\n") + "\n")
}

/// The `///` lines over line `at` of `lines`. Attributes (`#[must_use]`, `#[cfg(..)]`) sit between an item and its
/// docs.
fn docs_before<'a>(lines: &[&'a str], at: usize) -> Vec<&'a str> {
    let mut docs: Vec<&str> = lines[..at]
        .iter()
        .rev()
        // Attributes, also those over several lines (`#[diagnostic::on_unimplemented(` .. `)]`).
        .skip_while(|l| {
            doc_text(l, "///").is_none()
                && (l.trim_start().starts_with("#[") || l.starts_with("    ") || l.trim() == ")]")
        })
        .map_while(|l| doc_text(l, "///"))
        .collect();
    docs.reverse();
    docs
}

/// One row per variant of the enum that starts with `item`: its name and its rustdoc. Its fields are left out.
fn variants_page(source: &str, item: &str) -> Result<String> {
    anyhow::ensure!(source.lines().any(|l| l.starts_with(item)), "no `{item}`");
    let lines = source.lines().skip_while(|l| !l.starts_with(item)).skip(1);
    let mut page = "| Variant | Meaning |\n|---|---|\n".to_owned();
    let mut docs: Vec<&str> = vec![];
    for line in lines.take_while(|l| *l != "}") {
        let Some(own) = line.strip_prefix("    ").filter(|l| !l.starts_with(' ')) else { continue };
        if let Some(text) = doc_text(own, "///") {
            docs.push(text);
        } else if !own.starts_with("#[") && !own.starts_with('}') {
            let name: String = own.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            anyhow::ensure!(!docs.is_empty(), "variant `{name}` has no rustdoc");
            page.push_str(&format!("| `{name}` | {} |\n", docs.join(" ")));
            docs.clear();
        }
    }
    Ok(page)
}

/// A table of [`crate::settings::SETTINGS`]: every setting of a module with its default.
fn settings_page() -> String {
    let mut page = "| Setting | Required | Default | Description |\n|---|---|---|---|\n".to_owned();
    for (key, default, what) in crate::settings::SETTINGS {
        let (required, default) = default.map_or(("Yes", String::new()), |d| ("No", format!("`{d}`")));
        let what = what.replace('|', "\\|");
        let mut letters = what.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        page.push_str(&format!("| `{key}` | {required} | {default} | {first}{} |\n", letters.as_str()));
    }
    page
}

/// The Rust type of `format` as the generator picks it with `libs`.
fn format_cell(libs: &crate::settings::FormatLibs, format: crate::ir::types::Format) -> String {
    let path = crate::emit::rust::syntax::format_ty(libs, format).to_string();
    format!("`{}`", path.replace(' ', "").replace("::honig::", "api::"))
}

/// Every format in the order of its name.
fn formats_by_name() -> Vec<crate::ir::types::Format> {
    let mut all = crate::ir::types::Format::ALL.to_vec();
    all.sort_by_key(|f| f.name());
    all
}

/// What the formats accept whose type is not a text type of Honig.
const OTHER_TYPES: [(&str, &str); 5] = [
    ("base64url", "Bytes in the URL-safe alphabet of RFC 4648 section 5. Padding is optional."),
    ("char", "One Unicode character."),
    ("ipv4", "An IPv4 address as four decimal numbers."),
    ("ipv6", "An IPv6 address of RFC 4291 section 2.2."),
    ("time", "RFC 3339 `full-time` with an offset."),
];

/// What the type of each format accepts without a type feature, by the name of the format. For a checked text type
/// of Honig that is the rustdoc of its marker in `formats`, without the format that the rustdoc starts with.
fn accepted(formats: &str) -> Vec<(String, String)> {
    let mut accepts: Vec<(String, String)> =
        OTHER_TYPES.iter().map(|(format, what)| ((*format).to_owned(), (*what).to_owned())).collect();
    let mut lines = formats.lines();
    while lines.by_ref().any(|l| l.trim_start().starts_with("marker!(")) {
        let block: Vec<&str> = lines.by_ref().take_while(|l| l.trim() != ");").collect();
        let docs = block.iter().filter_map(|l| doc_text(l, "///")).collect::<Vec<_>>().join(" ");
        let mut rest = block.iter().map(|l| l.trim()).filter(|l| !l.starts_with("///"));
        let format = rest.nth(1).unwrap_or_default().trim_end_matches(',').trim_matches('"');
        let what = docs.split_once(": ").map_or(docs.as_str(), |(_, what)| what);
        let mut letters = what.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        accepts.push((format.to_owned(), format!("{first}{}", letters.as_str())));
    }
    accepts
}

/// One row per string format: its Rust type without the type features of Honig, its type with all of them and what
/// the first type accepts. The generator's own choice makes each type. A format that no feature changes has an empty
/// third cell.
fn formats_page(formats: &str) -> String {
    use crate::settings::FormatLibs;
    let none = FormatLibs::default();
    let all = FormatLibs { uuid: true, url: true, ipnet: true, jiff: true, ..Default::default() };
    let accepts = accepted(formats);
    let mut page = "| Format | Default type | Type with `uuid`, `url`, `ipnet` and `jiff` | Valid input |\n\
                    |---|---|---|---|\n"
        .to_owned();
    for f in formats_by_name() {
        let (plain, featured) = (format_cell(&none, f), format_cell(&all, f));
        let featured = if featured == plain { String::new() } else { featured };
        let what = accepts.iter().find(|(format, _)| format == f.name()).map(|(_, what)| what.as_str());
        page.push_str(&format!("| `{}` | {plain} | {featured} | {} |\n", f.name(), what.unwrap_or_default()));
    }
    page
}

/// The format table has one row per format in the order of its name, and each row says what its type accepts.
#[test]
fn the_format_table_lists_every_format_by_name() {
    let formats = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("honig").join("src").join("formats.rs")).unwrap();
    let page = formats_page(&formats);
    let rows: Vec<Vec<&str>> = page.lines().skip(2).map(|l| l.split(" | ").collect()).collect();
    let listed: Vec<&str> = rows.iter().map(|r| r[0].trim_start_matches("| ").trim_matches('`')).collect();
    let by_name: Vec<&str> = formats_by_name().iter().map(|f| f.name()).collect();
    assert_eq!(listed, by_name);
    for row in page.lines().skip(2) {
        let what = row.rsplit(" | ").next().unwrap().trim_end_matches(" |");
        assert!(what.starts_with(char::is_uppercase), "{row}");
    }
}

/// One row per file that the generated modules in `dirs` write, with their roots: its name and the first line of its
/// module docs.
fn module_files_page(dirs: &[&Path]) -> Result<String> {
    let mut written: Vec<String> = vec![];
    for dir in dirs {
        for entry in fs::read_dir(dir)? {
            written.push(entry?.file_name().to_string_lossy().into_owned());
        }
        // The root sits next to the directory with `mod_rs = false`, as in the e2e crate.
        if dir.with_extension("rs").is_file() {
            written.push("mod.rs".to_owned());
        }
    }
    written.sort();
    written.dedup();
    let mut listed: Vec<String> = crate::emit::rust::FILES.iter().map(|(file, _)| (*file).to_owned()).collect();
    listed.sort();
    anyhow::ensure!(written == listed, "`emit::rust::FILES` lists {listed:?} but a module contains {written:?}");
    let mut page = "| File | Contents |\n|---|---|\n".to_owned();
    for (file, what) in crate::emit::rust::FILES {
        page.push_str(&format!("| `{file}` | {what} |\n"));
    }
    Ok(page)
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| path.display().to_string())
}

/// The text of a doc comment line without `///` or `//!` and the space after it.
fn doc_text<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.trim_start().strip_prefix(marker)?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// The rustdoc of `item` and then one section per method of `block`, except the methods in `elsewhere`: another page
/// of the book shows those.
fn methods_page(source: &str, item: &str, block: &str, elsewhere: &[&str]) -> Result<String> {
    let lines: Vec<&str> = source.lines().collect();
    let find =
        |prefix: &str| lines.iter().position(|l| l.starts_with(prefix)).with_context(|| format!("no `{prefix}`"));
    let item_at = find(item)?;
    let start = find(block)?;
    let mut page = docs_before(&lines, item_at).join("\n") + "\n";
    for (i, line) in lines.iter().enumerate().skip(start + 1) {
        if *line == "}" {
            break;
        }
        if let Some(sig) = line.trim_start().strip_prefix("pub fn ") {
            let method = sig.split('(').next().unwrap_or(sig);
            let method = method.split('<').next().unwrap_or(method);
            if elsewhere.contains(&method) {
                continue;
            }
            page.push_str(&format!("\n### `{method}`\n\n{}\n", docs_before(&lines, i).join("\n")));
        }
    }
    Ok(page)
}

/// When generated code needs `honig` feature `name`, as [`crate::settings::FEATURES`] says.
fn turned_on(name: &str) -> String {
    use crate::settings::features::{FEATURES, Side, Trigger};
    match FEATURES.iter().find(|(n, _)| *n == name).map(|(_, t)| t) {
        Some(Trigger::Half(Side::Client)) => "Required for the client".to_owned(),
        Some(Trigger::Half(Side::Server)) => "Required for the server".to_owned(),
        Some(Trigger::Half(Side::Both)) => "Required for either half".to_owned(),
        Some(Trigger::Description) => "Required by the description".to_owned(),
        Some(Trigger::Library(_)) => "For this library".to_owned(),
        Some(Trigger::Types) => "For these types".to_owned(),
        Some(Trigger::Chosen) | None => "For large JSON bodies".to_owned(),
    }
}

/// A table of the `[features]` of `manifest`. It has the `##` comment of each feature, the first dependency that it
/// turns on and `when` generated code needs it. Not its version: a version bump would make the page stale. A feature without a `##`
/// comment is an error.
fn features_page(manifest: &str, when: impl Fn(&str) -> String) -> Result<String> {
    let doc: DocumentMut = manifest.parse()?;
    let mut page = "| Feature | Crate | Provides | Requirement |\n|---|---|---|---|\n".to_owned();
    let mut docs = vec![];
    let section = manifest.lines().skip_while(|l| *l != "[features]").skip(1);
    for line in section.take_while(|l| !l.starts_with('[')) {
        if let Some(text) = doc_text(line, "##") {
            docs.push(text);
        } else if let Some((name, _)) = line.split_once(" = ") {
            let deps = doc["features"][name].as_array().context(name.to_owned())?;
            let dep = deps.iter().find_map(|d| d.as_str()?.strip_prefix("dep:")).unwrap_or_default();
            anyhow::ensure!(!docs.is_empty(), "feature `{name}` has no `##` comment");
            let dep = if dep.is_empty() { String::new() } else { format!("`{dep}`") };
            page.push_str(&format!("| `{name}` | {dep} | {} | {} |\n", docs.join(" "), when(name)));
            docs.clear();
        }
    }
    Ok(page)
}

/// The intra-doc links of rustdoc (``[`Server`]``, ``[`serve`](__private::serve)``) as plain code. The book has no
/// item pages to link to.
fn plain_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[`") {
        let Some((code, tail)) = after.split_once("`]") else { break };
        out.push_str(before);
        out.push_str(&format!("`{code}`"));
        rest = tail.strip_prefix('(').and_then(|t| t.split_once(')')).map_or(tail, |(_, t)| t);
    }
    out.push_str(rest);
    out
}

#[test]
fn the_generator_lists_every_runtime_feature() {
    let manifest: DocumentMut = read(&super::root().join("honig").join("Cargo.toml")).unwrap().parse().unwrap();
    let mut runtime: Vec<&str> = manifest["features"].as_table().unwrap().iter().map(|(name, _)| name).collect();
    let mut listed: Vec<&str> = crate::settings::FEATURES.iter().map(|(name, _)| *name).collect();
    runtime.sort_unstable();
    listed.sort_unstable();
    assert_eq!(runtime, listed, "honig/Cargo.toml and crate::settings::FEATURES");
}

#[test]
fn methods_page_has_one_section_per_method() {
    let source = "/// The type.\npub struct T;\n\nimpl T {\n    /// Does a.\n    #[must_use]\n    pub fn a(&self) {}\n\n    pub fn b(&self) {}\n}\n";
    let page = methods_page(source, "pub struct T", "impl T {", &[]).unwrap();
    assert_eq!(page, "The type.\n\n### `a`\n\nDoes a.\n\n### `b`\n\n\n");
}

/// The crates.io README of `honig` lists every feature of its `Cargo.toml` and no other. A stale table is rewritten,
/// and the test fails so that the change is committed.
#[test]
fn the_readme_lists_every_feature() {
    let root = super::root().join("honig");
    let table = features_page(&read(&root.join("Cargo.toml")).unwrap(), turned_on).unwrap();
    let readme = read(&root.join("README.md")).unwrap();
    let (start, end) = ("written from Cargo.toml by src/tests/docs_pages.rs -->\n", "<!-- end features -->");
    let (head, rest) = readme.split_once(start).expect("the start marker");
    let (old, tail) = rest.split_once(end).expect("the end marker");
    if old != table {
        fs::write(root.join("README.md"), [head, start, &table, end, tail].concat()).unwrap();
    }
    assert_eq!(old, table, "rewrote the feature table of honig/README.md");
}

#[test]
fn features_page_has_one_row_per_feature() {
    let manifest = "[dependencies]\nx = { version = \"1\", optional = true }\n\n[features]\n## Adds x.\n# not shown\nx = [\"dep:x\"]\n## Adds\n## nothing.\nnone = []\n\n[dev-dependencies]\n";
    let page = features_page(manifest, |name| format!("{name} on")).unwrap();
    assert_eq!(
        page,
        "| Feature | Crate | Provides | Requirement |\n|---|---|---|---|\n| `x` | `x` | Adds x. | x on |\n| `none` |  | Adds nothing. | none on |\n"
    );
}

#[test]
fn a_feature_without_docs_is_an_error() {
    assert!(features_page("[features]\nx = []\n", str::to_owned).is_err());
}

#[test]
fn a_missing_enum_is_an_error() {
    assert!(variants_page("pub enum A {\n}\n", "pub enum B").is_err());
}

#[test]
fn intra_doc_links_become_code() {
    assert_eq!(plain_links("see [`Server`] and [`serve`](x::serve), [not]"), "see `Server` and `serve`, [not]");
}
