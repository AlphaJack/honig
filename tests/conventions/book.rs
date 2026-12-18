//! The Rust of the book is compiled and run. Every ```` ```rust ````, ```` ```yaml ```` and ```` ```toml ```` block
//! of `docs/book/src` only includes an anchor of a file that a test builds
//! (`{{#include ../../../tests/e2e/tests/v32_catalog/client.rs:client}}`). So an example cannot drift from the code
//! that it shows. It comes from the running example, the catalog of `examples/shop`, so the examples of every page
//! call one API.

use std::fs;

use honig::http::StatusCode;

use super::support::root;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The target of an `{{#include}}` line, or of a `{{#rustdoc_include}}` line that hides the rest of its file: `a.rs:x`.
fn included(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("{{#include ").or_else(|| line.strip_prefix("{{#rustdoc_include "))?;
    rest.strip_suffix("}}")
}

/// The `file:line` of each Rust, YAML or TOML block in `text` that contains anything but `{{#include}}` lines.
fn hand_written(file: &str, text: &str) -> Vec<String> {
    let mut found = vec![];
    let mut block: Option<(usize, bool)> = None;
    for (i, line) in text.lines().enumerate() {
        match (&mut block, line.trim_start()) {
            (None, fence) if ["```rust", "```yaml", "```toml"].iter().any(|lang| fence.starts_with(lang)) => {
                block = Some((i + 1, false));
            }
            (Some((start, written)), "```") => {
                if *written {
                    found.push(format!("{file}:{start}"));
                }
                block = None;
            }
            (Some((_, written)), code) if !code.is_empty() && included(code).is_none() => *written = true,
            _ => {}
        }
    }
    found
}

#[test]
fn code_in_the_book_comes_from_tested_files() {
    let found: Vec<String> = book_pages().iter().flat_map(|(file, text)| hand_written(file, text)).collect();
    assert!(
        found.is_empty(),
        "Rust, YAML and TOML blocks written in the book, not included from a tested file:\n{}",
        found.join("\n")
    );
}

/// The `file:line` of each `console` or `json` block in `text` that shows output written by hand: a line that is no
/// `$ ` command and no `{{#include}}`. Output comes from a run, under `docs/book/src/generated`.
fn hand_written_output(file: &str, text: &str) -> Vec<String> {
    let mut found = vec![];
    let mut block: Option<(usize, bool)> = None;
    for (i, line) in text.lines().enumerate() {
        match (&mut block, line.trim_start()) {
            (None, fence) if fence == "```console" || fence == "```json" => block = Some((i + 1, false)),
            (Some((start, written)), "```") => {
                if *written {
                    found.push(format!("{file}:{start}"));
                }
                block = None;
            }
            (Some((_, written)), shown)
                if !shown.is_empty() && !shown.starts_with("$ ") && included(shown).is_none() =>
            {
                *written = true;
            }
            _ => {}
        }
    }
    found
}

#[test]
fn output_in_the_book_comes_from_a_run() {
    let found: Vec<String> = book_pages().iter().flat_map(|(file, text)| hand_written_output(file, text)).collect();
    assert!(found.is_empty(), "output written in the book, not included from a run:\n{}", found.join("\n"));
}

#[test]
fn a_command_alone_or_an_include_passes() {
    let page = "```console\n$ cd shop\n```\n\n```console\n{{#include generated/run/x.console}}\n```\n\n\
                ```json\n{\"id\": 0}\n```\n";
    assert_eq!(hand_written_output("p.md", page), ["p.md:9"]);
}

/// Where the Rust of the running example is: the shop itself and the tests of its two APIs.
const RUNNING_EXAMPLE: [&str; 4] =
    ["examples/shop/", "tests/e2e/tests/v32_catalog/", "tests/e2e/tests/public/", "tests/e2e/tests/internal/"];

/// The `file:line: target` of each Rust include in `text` that is not from the running example.
fn elsewhere(file: &str, text: &str) -> Vec<String> {
    let mut found = vec![];
    let mut rust = false;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim_start();
        if line.starts_with("```") {
            rust = line.starts_with("```rust");
            continue;
        }
        let Some(target) = included(line).and_then(|t| t.strip_prefix("../../../")) else {
            continue;
        };
        let known = RUNNING_EXAMPLE.iter().any(|dir| target.starts_with(dir));
        if rust && !known {
            found.push(format!("{file}:{}: {target}", i + 1));
        }
    }
    found
}

#[test]
fn rust_in_the_book_calls_the_running_example() {
    let found: Vec<String> = book_pages().iter().flat_map(|(file, text)| elsewhere(file, text)).collect();
    assert!(found.is_empty(), "Rust in the book that is not from the honey shop:\n{}", found.join("\n"));
}

/// The inline code spans of `text` outside its code blocks that call with arguments, such as
/// `` `api::Granted::new((), scopes)` ``: a name and a `(` whose arguments contain a `,`, a `&` or a `|`.
fn calls(text: &str) -> Vec<&str> {
    let mut block = false;
    text.lines()
        .filter(|line| {
            block ^= line.trim_start().starts_with("```");
            !block && !line.trim_start().starts_with("```")
        })
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .filter(|span| {
            span.split_once('(').is_some_and(|(name, args)| {
                name.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    && args.contains(')')
                    && args.contains([',', '&', '|'])
            })
        })
        .collect()
}

/// A call with arguments in the prose of the book is one that the running example compiles, character for character.
/// Any other is a signature that no compiler checked: the prose gives the name of the function instead.
#[test]
fn calls_in_the_prose_are_compiled() {
    let code: String = RUNNING_EXAMPLE
        .iter()
        .flat_map(|dir| walk(&root().join(dir)))
        .map(|f| fs::read_to_string(f).unwrap())
        .collect();
    let found: Vec<String> = book_pages()
        .iter()
        .flat_map(|(file, text)| {
            calls(text).into_iter().filter(|call| !code.contains(call)).map(move |call| format!("{file}: `{call}`"))
        })
        .collect();
    assert!(
        found.is_empty(),
        "calls in the prose of the book that the running example does not compile:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_call_with_arguments_is_found() {
    let page = "`a(b, c)` and `d()` and `e(&f)`\n```rust\ng(h, i)\n```\n`Granted` `j(k)` `^(a|b)$`\n";
    assert_eq!(calls(page), ["a(b, c)", "e(&f)"]);
}

#[test]
fn only_the_running_example_passes() {
    let page = "```rust\n{{#include ../../../examples/shop/src/lib.rs:catalog}}\n```\n\n```rust\n\
                {{#include ../../../tests/e2e/tests/v32_coverage.rs:media}}\n```\n\n```yaml\n\
                {{#include ../../../tests/fixtures/v32/coverage.yaml:x}}\n```\n\n```rust\n\
                {{#rustdoc_include ../../../tests/e2e/tests/v32_coverage.rs:feed}}\n```\n";
    let found = ["p.md:6: tests/e2e/tests/v32_coverage.rs:media", "p.md:14: tests/e2e/tests/v32_coverage.rs:feed"];
    assert_eq!(elsewhere("p.md", page), found);
}

#[test]
fn only_includes_pass() {
    let page = "```rust\n{{#include a.rs:x}}\n```\n\n```rust\nlet x = 1;\n```\n\n```toml\nx = 1\n```\n\n\
                ```rust\n{{#rustdoc_include a.rs:y}}\n```\n";
    assert_eq!(hand_written("p.md", page), ["p.md:5", "p.md:9"]);
}

/// The `file:line` of each include of an anchor that another include of `pages` also shows, on the same page or
/// another. The introduction previews two snippets of the tutorial, so its includes do not count.
fn repeated(pages: &[(String, String)]) -> Vec<String> {
    let mut places: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (file, text) in pages.iter().filter(|(file, _)| !file.ends_with("/introduction.md")) {
        for (i, line) in text.lines().enumerate() {
            if let Some(target) = included(line.trim_start()) {
                places.entry(target).or_default().push(format!("{file}:{}", i + 1));
            }
        }
    }
    places.into_values().filter(|found| found.len() > 1).flatten().collect()
}

#[test]
fn the_book_includes_an_anchor_once() {
    let found = repeated(&written_pages());
    assert!(found.is_empty(), "an anchor included more than once in the book:\n{}", found.join("\n"));
}

#[test]
fn a_second_include_of_an_anchor_is_found() {
    let page = |file: &str, text: &str| (file.to_owned(), text.to_owned());
    let pages = [
        page("p.md", "{{#include a.yaml:x}}\n\n{{#include a.rs:x}}\n{{#include a.yaml:x}}\n"),
        page("q.md", "{{#include a.rs:x}}\n{{#include a.rs:y}}\n"),
        page("src/introduction.md", "{{#include a.rs:y}}\n"),
    ];
    assert_eq!(repeated(&pages), ["p.md:3", "q.md:1", "p.md:1", "p.md:4"]);
}

/// The text of every page of the book and of the two READMEs that a person writes, by its path from the root.
fn written_pages() -> Vec<(String, String)> {
    let mut pages = book_pages();
    pages.extend([root().join("README.md"), root().join("honig").join("README.md")].map(|p| page(&p)));
    pages
}

/// Each page of the book as its path from the workspace and its text.
pub(super) fn book_pages() -> Vec<(String, String)> {
    let book = root().join("docs").join("book").join("src");
    fs::read_dir(&book)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .map(|p| page(&p))
        .collect()
}

/// The path of `p` from the workspace and its text.
fn page(p: &Path) -> (String, String) {
    (p.strip_prefix(root()).unwrap().display().to_string(), fs::read_to_string(p).unwrap())
}

/// The text of `path` from the root.
fn source(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap()
}

/// The version that a manifest of the workspace asks of `krate`, as written: `0.33`, `=1.0.0-alpha.11`.
fn required(krate: &str) -> Option<String> {
    let manifests = ["Cargo.toml", "honig/Cargo.toml", "tests/e2e/Cargo.toml", "examples/shop/Cargo.toml"];
    manifests.iter().find_map(|m| {
        source(m).lines().find_map(|line| {
            let rest = line.strip_prefix(krate)?.trim_start().strip_prefix('=')?.trim_start();
            let rest = rest.strip_prefix('"').or_else(|| rest.split("version = \"").nth(1))?;
            rest.split('"').next().map(str::to_owned)
        })
    })
}

/// Each `` `crate` version `` in `text`, such as `` `opentelemetry` 0.33 ``.
fn versions(text: &str) -> Vec<(String, String)> {
    let mut found = vec![];
    for (i, _) in text.match_indices("` ") {
        let (Some(before), Some(after)) = (text.get(..i), text.get(i + 2..)) else { continue };
        let Some(krate) = before.rfind('`').and_then(|open| before.get(open + 1..)) else { continue };
        let version: String =
            after.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '=' | '-')).collect();
        let version = version.trim_end_matches(['.', '-']);
        let is_version =
            version.trim_start_matches('=').starts_with(|c: char| c.is_ascii_digit()) && version.contains('.');
        if is_version && krate.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            found.push((krate.to_owned(), version.to_owned()));
        }
    }
    found
}

/// A crate version in the docs is the one that the workspace asks for: a bump that changes behavior shows on the page.
#[test]
fn versions_in_the_docs_are_the_ones_the_workspace_asks_for() {
    let mut wrong = vec![];
    for (page, text) in written_pages() {
        for (krate, version) in versions(&text) {
            let asked = required(&krate);
            if asked.as_deref() != Some(version.as_str()) {
                wrong.push(format!("{page}: `{krate}` {version}, the workspace asks for {asked:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_version_follows_its_crate_name() {
    let text = "built against `opentelemetry` 0.33. Only `http-cache-reqwest` =1.0.0-alpha.11, and `serde` derives.";
    let found = versions(text);
    assert_eq!(
        found,
        [("opentelemetry".into(), "0.33".into()), ("http-cache-reqwest".into(), "=1.0.0-alpha.11".into())]
    );
}

/// The Rust version that "Getting started" asks for is the one of the workspace.
#[test]
fn the_rust_version_in_the_book_is_the_one_of_the_workspace() {
    let manifest = source("Cargo.toml");
    let version = manifest.lines().find_map(|l| l.strip_prefix("rust-version = ")).unwrap().trim_matches('"');
    let needed = format!("Rust {version} or newer");
    assert!(source("docs/book/src/getting-started.md").contains(&needed), "the page should say {needed}");
}

/// The anchor that mdBook gives a heading: lowercase, a space as `-`, and only letters, digits, `-` and `_` kept.
fn anchor(heading: &str) -> String {
    let kept = |c: char| match c {
        ' ' => Some('-'),
        c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
        _ => None,
    };
    heading.trim().to_lowercase().chars().filter_map(kept).collect()
}

/// The anchors of the headings of the page at `path`, and of each page that it includes whole.
fn anchors(path: &Path) -> Vec<String> {
    let (mut found, mut fenced) = (vec![], false);
    for line in fs::read_to_string(path).unwrap().lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if fenced {
        } else if let Some(page) = included(line.trim()).filter(|t| Path::new(t).extension().is_some_and(|e| e == "md"))
        {
            let dir = path.parent().unwrap().to_path_buf();
            found.extend(anchors(&page.split('/').fold(dir, |p, part| p.join(part))));
        } else if line.starts_with('#') {
            found.push(anchor(line.trim_start_matches('#')));
        }
    }
    found
}

/// A link to a heading, `[Types](types.md#build-a-struct)` or `[below](#options)`, points at a heading that the page
/// has. mdBook builds a link to a missing heading without a word.
#[test]
fn links_to_a_heading_find_it() {
    let book = root().join("docs").join("book").join("src");
    let mut broken = vec![];
    for entry in fs::read_dir(&book).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let mut fenced = false;
        for (i, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            fenced ^= line.trim_start().starts_with("```");
            let targets = line.split("](").skip(1).filter_map(|rest| rest.split_once(')')).map(|(target, _)| target);
            for (target, (page, wanted)) in targets.filter_map(|t| Some((t, t.split_once('#')?))) {
                let to = if page.is_empty() { path.clone() } else { book.join(page) };
                let local = !page.contains(':') && to.extension().is_some_and(|e| e == "md");
                if !fenced && local && !anchors(&to).iter().any(|a| a == wanted) {
                    let file = path.strip_prefix(root()).unwrap().display();
                    broken.push(format!("{file}:{}: {target}", i + 1));
                }
            }
        }
    }
    assert!(broken.is_empty(), "links to a heading that the page does not have:\n{}", broken.join("\n"));
}

/// The headings of `text` outside its code blocks, without their `#`: the first is the title of the page.
fn headings(text: &str) -> Vec<&str> {
    let mut fenced = false;
    let mut found = vec![];
    for line in text.lines() {
        fenced ^= line.trim_start().starts_with("```");
        if !fenced && line.starts_with('#') {
            found.push(line.trim_start_matches('#').trim());
        }
    }
    found
}

/// The `file:line: [label](target)` of each link in `text` to a page of `pages` whose label is neither that page's
/// title nor the heading that it links to. A link inside a sentence that starts in lower case, such as
/// `[layer](layers.md)`, is a word of that sentence and passes, unless it is on a `Next:` line.
fn mislabeled(file: &str, text: &str, pages: &BTreeMap<&str, Vec<&str>>) -> Vec<String> {
    let same = |a: &str, b: &str| a.replace('`', "").to_lowercase() == b.replace('`', "").to_lowercase();
    let page_name = Path::new(file).file_name().unwrap().to_str().unwrap();
    let mut found = vec![];
    let mut fenced = false;
    for (i, line) in text.lines().enumerate() {
        fenced ^= line.trim_start().starts_with("```");
        let mut rest = line;
        while let Some((_, opened)) = rest.split_once('[').filter(|_| !fenced) {
            let Some((label, tail)) = opened.split_once("](") else { break };
            let Some((target, next)) = tail.split_once(')') else { break };
            if label.contains(']') {
                rest = opened;
                continue;
            }
            rest = next;
            let (page, heading) = target.split_once('#').map_or((target, None), |(p, h)| (p, Some(h)));
            let Some(titled) = pages.get(if page.is_empty() { page_name } else { page }) else { continue };
            let checked = label.starts_with(char::is_uppercase) || line.starts_with("Next:");
            let linked = heading.and_then(|h| titled.iter().find(|t| anchor(t) == h));
            if checked && !same(label, titled[0]) && !linked.is_some_and(|t| same(label, t)) {
                found.push(format!("{file}:{}: [{label}]({target})", i + 1));
            }
        }
    }
    found
}

/// A link labeled like a title is labeled with the title of its page or of its heading, so a renamed page leaves no
/// old name behind.
#[test]
fn links_are_labeled_with_their_title() {
    let pages = book_pages();
    let titles: BTreeMap<&str, Vec<&str>> = pages
        .iter()
        .map(|(file, text)| (Path::new(file).file_name().unwrap().to_str().unwrap(), headings(text)))
        .filter(|(_, found)| !found.is_empty())
        .collect();
    let found: Vec<String> = pages.iter().flat_map(|(file, text)| mislabeled(file, text, &titles)).collect();
    assert!(found.is_empty(), "links labeled with another name than the title they link to:\n{}", found.join("\n"));
}

#[test]
fn an_old_label_is_found() {
    let titles = BTreeMap::from([("types.md", vec!["Build values of the generated types", "Build a struct"])]);
    let page = "See [Types](types.md) and [Build a struct](types.md#build-a-struct).\n\
                Also [`new`](types.md#build-a-struct), [the types](types.md) and [Types](types.md#build-a-struct).\n\
                Next: [types](types.md).\n";
    assert_eq!(
        mislabeled("p.md", page, &titles),
        ["p.md:1: [Types](types.md)", "p.md:2: [Types](types.md#build-a-struct)", "p.md:3: [types](types.md)"]
    );
}

#[test]
fn a_heading_becomes_its_anchor() {
    assert_eq!(anchor(" Add Honig to your crate"), "add-honig-to-your-crate");
    assert_eq!(anchor(" `generate --check`"), "generate---check");
}

/// The `file:line` of each table header in `text` below a module table, such as `[package.metadata.honig.api.derives]`.
fn subtables(file: &str, text: &str) -> Vec<String> {
    let header = |line: &str| {
        let path = line.trim().strip_prefix("[package.metadata.honig.")?.strip_suffix(']')?;
        path.contains('.').then_some(())
    };
    text.lines().enumerate().filter(|(_, l)| header(l).is_some()).map(|(i, _)| format!("{file}:{}", i + 1)).collect()
}

/// A setting with a table of its own is written on one line in the module table, as `client = { .. }` is. So every
/// example has one shape: the header of the module and one line per setting.
#[test]
fn settings_examples_have_no_table_below_the_module() {
    let found: Vec<String> = written_pages().iter().flat_map(|(file, text)| subtables(file, text)).collect();
    assert!(found.is_empty(), "write the setting on one line in the module table:\n{}", found.join("\n"));
}

#[test]
fn a_table_below_a_module_is_found() {
    let page = "[package.metadata.honig.api]\nderives = { Order = [\"Hash\"] }\n[package.metadata.honig.api.derives]\n";
    assert_eq!(subtables("page.md", page), ["page.md:3"]);
}

/// The Overlay versions that the page of the overlays gives are the ones that `overlay::apply` accepts.
#[test]
fn the_overlay_versions_in_the_book_are_the_accepted_ones() {
    let overlay = source("src/overlay.rs");
    let list = overlay.lines().find_map(|l| l.trim().strip_prefix("if ![")).unwrap();
    let all: Vec<&str> =
        list.split("].iter()").next().unwrap().split(", ").map(|v| v.trim_matches(['"', '.'])).collect();
    let range = format!("Overlay {} to {}", all[0], all[all.len() - 1]);
    assert!(source("docs/book/src/project.md").contains(&range), "the page of the overlays should say {range}");
}

/// Each `api::`, `honig::`, `ops::` or `types::` path in the docs, such as `api::Nullable::Absent`, without generics or
/// arguments.
fn paths(text: &str) -> Vec<String> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|code| ["api::", "honig::", "ops::", "types::"].iter().any(|prefix| code.starts_with(prefix)))
        .map(|code| code.split(['<', '(', ' ', '!']).next().unwrap_or_default().trim_end_matches(':').to_owned())
        .collect()
}

/// Each name in an `api::` or `honig::` path of the docs exists. A member such as `Absent` in `api::Nullable::Absent`
/// is a word of the file that defines `Nullable`, and any other name a word of Honig's source or of a generated
/// module. So a rename such as `Response::Success` to `Response::Successful` cannot leave the old name on a page.
#[test]
fn names_in_the_docs_exist() {
    let files: Vec<String> = ["honig/src", "tests/e2e/src", "examples/shop/src/api"]
        .iter()
        .flat_map(|dir| walk(&root().join(dir)))
        .map(|f| fs::read_to_string(f).unwrap())
        .collect();
    let words = |text: &str| -> BTreeSet<String> {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map(str::to_owned).collect()
    };
    let everywhere = words(&files.concat());
    let defining = |ty: &str| {
        let defines = |file: &str, kind: &str| {
            let item = format!("pub {kind} {ty}");
            file.match_indices(&item).any(|(at, _)| {
                file.get(at + item.len()..)
                    .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
            })
        };
        files.iter().find(|f| ["enum", "struct", "trait"].iter().any(|k| defines(f, k)))
    };
    let mut missing = vec![];
    for (page, text) in written_pages() {
        for path in paths(&text) {
            let names: Vec<&str> = path.split("::").skip(1).collect();
            for (i, name) in names.iter().enumerate() {
                let known = match i.checked_sub(1).and_then(|p| defining(names[p])) {
                    Some(file) => words(file).contains(*name),
                    None => everywhere.contains(*name),
                };
                if !known {
                    missing.push(format!("{page}: `{path}` has no `{name}`"));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

/// The `.rs` files under `dir`.
fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files = vec![];
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    files
}

#[test]
fn a_path_drops_its_generics_and_arguments() {
    let text = "is `api::Nullable<T>`, `api::Nullable::Value(T)`, `honig::object!`, `ops::get_product::Params::new()`, \
                `types::Product` and `cargo add`.";
    assert_eq!(
        paths(text),
        ["api::Nullable", "api::Nullable::Value", "honig::object", "ops::get_product::Params::new", "types::Product"]
    );
}

/// The text that a page shows: each `{{#include file:anchor}}` replaced by the lines of that anchor.
fn expanded(text: &str) -> String {
    let book = root().join("docs").join("book").join("src");
    let mut out = String::new();
    for line in text.lines() {
        let Some(target) = included(line.trim_start()) else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        let (file, anchor) = target.split_once(':').unwrap_or((target, ""));
        let source = fs::read_to_string(book.join(file)).unwrap_or_default();
        let lines = source.lines().skip_while(|l| !anchor.is_empty() && !l.contains(&format!("ANCHOR: {anchor}")));
        for l in lines.take_while(|l| anchor.is_empty() || !l.contains(&format!("ANCHOR_END: {anchor}"))) {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

/// The names that a `pub use` line of `lib.rs` exports: `a::{B, c}` gives `B` and `c`. A crate that it re-exports
/// whole (`pub use http;`) gives none.
fn exported(line: &str) -> Vec<&str> {
    let Some((_, items)) = line.trim_end_matches(';').rsplit_once("::") else { return vec![] };
    items.trim_matches(|c| c == '{' || c == '}').split(',').map(str::trim).collect()
}

/// Every public name of the runtime outside `__private` appears in the book with its includes expanded, or is
/// `#[doc(hidden)]`: a user writes it, so a page shows it.
#[test]
fn the_book_shows_every_public_runtime_name() {
    let text: String = book_pages().iter().map(|(_, t)| expanded(t)).collect();
    let words: BTreeSet<&str> = text.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
    let mut hidden = false;
    let mut unseen = vec![];
    for line in source("honig/src/lib.rs").lines().take_while(|l| !l.starts_with("pub mod __private")) {
        if line == "#[doc(hidden)]" {
            hidden = true;
        } else if let Some(names) = line.strip_prefix("pub use ").map(exported) {
            unseen.extend(names.into_iter().filter(|n| !hidden && !words.contains(n)).map(str::to_owned));
            hidden = false;
        } else if !line.starts_with("#[") && !line.starts_with("///") {
            hidden = false;
        }
    }
    assert!(unseen.is_empty(), "show each in the book, or hide it with `#[doc(hidden)]`: {unseen:?}");
}

/// The status of each `S::NAME` that `Rejection::status` returns: 406 for `S::NOT_ACCEPTABLE`.
fn rejection_statuses() -> BTreeSet<u16> {
    let source = source("honig/src/reject.rs");
    let body = source.split("pub fn status(&self)").nth(1).unwrap().split("\n    }\n").next().unwrap();
    let named = |name: &str, code: u16| {
        StatusCode::from_u16(code)
            .ok()
            .and_then(|s| s.canonical_reason())
            .is_some_and(|reason| reason.to_uppercase().replace(' ', "_") == name)
    };
    body.split("S::")
        .skip(1)
        .map(|rest| {
            let name: String = rest.chars().take_while(|c| c.is_ascii_uppercase() || *c == '_').collect();
            (100..600).find(|&code| named(&name, code)).unwrap_or_else(|| panic!("no status is named {name}"))
        })
        .collect()
}

/// The lines of the first ```` ```mermaid ```` block of `text`.
fn diagram(text: &str) -> String {
    let rest = text.split("```mermaid\n").nth(1).unwrap_or_default();
    rest.split("```").next().unwrap_or_default().to_owned()
}

/// Each status that the server refuses a request with has a row on the page of server errors and an edge in the
/// diagram of a request: a new rejection shows on both pages.
#[test]
fn the_server_pages_show_every_status_of_a_rejection() {
    let errors = source("docs/book/src/server-errors.md");
    let steps = diagram(&source("docs/book/src/request-handling.md"));
    let mut missing = vec![];
    for status in rejection_statuses() {
        if !errors.contains(&format!("| `{status}` |")) {
            missing.push(format!("server-errors.md has no row for `{status}`"));
        }
        if !steps.contains(&status.to_string()) {
            missing.push(format!("the diagram of request-handling.md has no `{status}`"));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

/// The fields that the server opens the span of a request with, such as `otel.name` and `operation`.
fn span_fields() -> Vec<String> {
    let source = source("honig/src/server/event.rs");
    let span = source.split("tracing::info_span!(").nth(1).unwrap().split("))").next().unwrap();
    span.lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(field, _)| field.trim().trim_matches('"').to_owned())
        .collect()
}

/// Each field of the span of a request has a row in the table of the observability page.
#[test]
fn the_span_table_lists_every_field() {
    let page = source("docs/book/src/observability.md");
    let rows: Vec<&str> = page.lines().filter(|l| l.starts_with("| ")).collect();
    let missing: Vec<String> =
        span_fields().into_iter().filter(|field| !rows.iter().any(|row| row.contains(&format!("`{field}`")))).collect();
    assert!(missing.is_empty(), "observability.md has no row for {missing:?}");
}

/// `text` with each run of digits and each `{placeholder}` as `#`, so `matches 2 of` and `matches {hits} of` agree.
fn shape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            while chars.next_if(char::is_ascii_digit).is_some() {}
            out.push('#');
        } else if c == '{' && chars.clone().take_while(|&c| c != '}').all(|c| c.is_ascii_alphanumeric() || c == '_') {
            while chars.next().is_some_and(|c| c != '}') {}
            out.push('#');
        } else {
            out.push(c);
        }
    }
    out
}

/// Each message that a page quotes with code in it, as in `` `saleEnds` is required ``, is one that the generated code
/// writes, so a reworded message cannot leave the old words on a page.
#[test]
fn quoted_messages_are_the_generated_ones() {
    let sources: String = ["src/emit", "examples/shop/src/api", "honig/src"]
        .iter()
        .flat_map(|dir| walk(&root().join(dir)))
        .map(|f| shape(&fs::read_to_string(f).unwrap()))
        .collect();
    let mut unknown = vec![];
    for (page, text) in book_pages() {
        let prose: String = text.lines().filter(|l| !l.trim_start().starts_with("```")).collect::<Vec<_>>().join("\n");
        for message in prose.split("``").skip(1).step_by(2).map(str::trim) {
            if !sources.contains(&shape(message)) {
                unknown.push(format!("{page}: {message}"));
            }
        }
    }
    assert!(unknown.is_empty(), "no code writes these messages:\n{}", unknown.join("\n"));
}

#[test]
fn a_message_matches_its_format_string() {
    assert_eq!(shape("matches 2 of `oneOf`"), shape("matches {hits} of `oneOf`"));
    assert_eq!(shape("a {b c} {}"), "a {b c} #");
}

/// The `file:line` of each line of `text` outside its code blocks that gives a measurement: a share in `%`, a factor
/// such as "4 times as much" or a duration in seconds.
fn measured(file: &str, text: &str) -> Vec<String> {
    let mut block = false;
    let mut found = vec![];
    for (i, line) in text.lines().enumerate() {
        block ^= line.trim_start().starts_with("```");
        let measures = line.contains('%') || line.contains("times as") || line.contains("seconds");
        if !block && measures {
            found.push(format!("{file}:{}", i + 1));
        }
    }
    found
}

/// Performance gives advice and no number: no bench in the repository reproduces one, and a reader's load differs.
#[test]
fn performance_gives_no_measured_number() {
    let (file, text) = page(&root().join("docs").join("book").join("src").join("performance.md"));
    let found = measured(&file, &text);
    assert!(found.is_empty(), "measurements on the performance page:\n{}", found.join("\n"));
}

#[test]
fn a_measurement_is_found() {
    let page = "cuts about 20%\n```text\n50%\n```\nabout 4 times as much\ntakes 17 seconds\na second runtime\n";
    assert_eq!(measured("p.md", page), ["p.md:1", "p.md:5", "p.md:6"]);
}

/// Each feature that a `cargo add honig` line of `text` turns on, such as `server` in
/// `cargo add honig --features server,reqwest`.
fn added_features(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix("cargo add honig"))
        .filter_map(|rest| rest.split_once("--features ").map(|(_, features)| features))
        .flat_map(|features| features.split_whitespace().next().unwrap_or_default().split(','))
        .collect()
}

/// A `cargo add honig` line that a reader pastes turns on features that `honig` has.
#[test]
fn the_features_that_the_docs_add_exist() {
    let manifest = source("honig/Cargo.toml");
    let section = manifest.split("\n[features]\n").nth(1).unwrap().split("\n[").next().unwrap();
    let features: BTreeSet<&str> =
        section.lines().filter_map(|line| line.split_once(" = ")).map(|(name, _)| name).collect();
    let missing: Vec<String> = written_pages()
        .iter()
        .flat_map(|(page, text)| {
            added_features(text).into_iter().filter(|f| !features.contains(f)).map(move |f| format!("{page}: `{f}`"))
        })
        .collect();
    assert!(missing.is_empty(), "features that `honig` does not have:\n{}", missing.join("\n"));
}

#[test]
fn the_features_of_a_cargo_add_line_are_found() {
    let page = "   cargo add honig@=x.y.z --features client,pattern\ncargo add serde --features derive\n\
                prints the `cargo add honig --features ...` line\ncargo add honig --features gloo-net\n";
    assert_eq!(added_features(page), ["client", "pattern", "gloo-net"]);
}

/// The first two `##` headings of a page that shows a whole program of `examples/shop/examples`, unless they are
/// `Run it` and `The program`: each example page starts with what the program prints and then the program.
fn misshapen(text: &str) -> Option<Vec<&str>> {
    let headings: Vec<&str> = text.lines().filter(|line| line.starts_with("## ")).take(2).collect();
    let program = "{{#include ../../../examples/shop/examples/";
    let shows_program = text.lines().any(|line| line.strip_prefix(program).is_some_and(|rest| !rest.contains(':')));
    (shows_program && headings != ["## Run it", "## The program"]).then_some(headings)
}

#[test]
fn an_example_page_starts_with_its_run_and_its_program() {
    let found: Vec<String> = book_pages()
        .iter()
        .filter_map(|(file, text)| misshapen(text).map(|headings| format!("{file}: {headings:?}")))
        .collect();
    assert!(found.is_empty(), "example pages that do not start with `Run it` and `The program`:\n{}", found.join("\n"));
}

#[test]
fn a_program_after_other_headings_is_found() {
    let program = "{{#include ../../../examples/shop/examples/a.rs}}";
    assert_eq!(misshapen(&format!("## Run it\n## The program\n{program}\n## More\n")), None);
    let late = format!("## Describe it\n## Run it\n## The program\n{program}\n");
    assert_eq!(misshapen(&late), Some(vec!["## Describe it", "## Run it"]));
    assert_eq!(misshapen("## Reference\n## More\n{{#include ../../../examples/shop/examples/a.rs:main}}\n"), None);
}

/// The book calls a page that runs one program of the shop an example, in its file name and in its text.
#[test]
fn the_book_says_example_and_never_recipe() {
    let recipes: Vec<String> = written_pages()
        .into_iter()
        .filter(|(page, text)| page.contains("recipe") || text.to_lowercase().contains("recipe"))
        .map(|(page, _)| page)
        .collect();
    assert!(recipes.is_empty(), "pages that say recipe:\n{}", recipes.join("\n"));
}

/// Each `Params::default()` of `code`, and each `Params::new(value)` with one value that is the whole argument of a
/// call, such as `client.get_product(ops::get_product::Params::new(id))`, where `client.get_product(id)` compiles.
fn wrapped(code: &str) -> Vec<&str> {
    let mut found: Vec<&str> = code.matches("Params::default()").collect();
    for (start, _) in code.match_indices("Params::new(") {
        let open = start + "Params::new(".len();
        let mut depth = 1;
        let mut comma = false;
        let close = code.get(open..).unwrap_or_default().char_indices().find_map(|(i, c)| {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 1 => comma = true,
                _ => {}
            }
            (depth == 0).then_some(open + i)
        });
        let call = close.filter(|&close| close > open && !comma).and_then(|close| code.get(start..=close));
        let after = close.and_then(|close| code.get(close + 1..)).unwrap_or_default();
        if let Some(call) = call
            && after.starts_with(')')
        {
            found.push(call);
        }
    }
    found
}

/// A program of the shop passes one value to a client call as it is, as the book teaches.
#[test]
fn a_program_passes_one_value_without_params() {
    let found: Vec<String> = walk(&root().join("examples").join("shop").join("examples"))
        .into_iter()
        .flat_map(|file| {
            let code = fs::read_to_string(&file).unwrap();
            wrapped(&code).into_iter().map(|call| format!("{}: `{call}`", file.display())).collect::<Vec<_>>()
        })
        .collect();
    assert!(found.is_empty(), "calls that wrap one value in `Params`:\n{}", found.join("\n"));
}

#[test]
fn a_wrapped_value_is_found() {
    let code = "c.get(ops::get::Params::new(id + f(1))).await; c.put(ops::put::Params::new(id, photo)).await;\n\
                let params = ops::get::Params::new(0); c.list(ops::list::Params::new());\n\
                c.all(ops::all::Params::default());";
    assert_eq!(wrapped(code), ["Params::default()", "Params::new(id + f(1))"]);
}

/// A table cell is a phrase that reads without its header.
///
/// It ends without a period, on a page and on a generated page.
#[test]
fn table_cells_end_without_a_period() {
    let generated = root().join("docs").join("book").join("src").join("generated");
    let pages = book_pages().into_iter().chain(
        fs::read_dir(generated)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "md"))
            .map(|p| page(&p)),
    );
    let found: Vec<String> = pages
        .flat_map(|(file, text)| {
            text.lines()
                .filter(|l| l.starts_with('|') && (l.ends_with(". |") || l.contains(". | ")))
                .map(|l| format!("{file}: {l}"))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(found.is_empty(), "table cells that end with a period:\n{}", found.join("\n"));
}
