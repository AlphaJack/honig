//! What the book shows a command print comes from running it, under `docs/book/src/generated`:
//! - `run`: the output of each example of the shop;
//! - `tutorial`: what `cargo honig generate` and `cargo check` print for each change of the tutorial, and what the
//!   shop and `curl` print when the tutorial runs them;
//! - `cli`: each message of `cargo honig` that a page quotes. The README can't include a file, so its block of `init`
//!   is rewritten in place.
//!
//! The page includes that file, so it cannot drift from the code. A stale file is rewritten and the test fails. Commit
//! the new file.

#![expect(clippy::disallowed_methods, reason = "runs the examples and writes their output for the book")]

use std::path::{Path, PathBuf};
use std::process::Command;

/// The command that the book shows for an example of the shop, up to its name.
const RUN: [&str; 4] = ["run", "--package", "shop", "--example"];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn out_dir() -> PathBuf {
    root().join("docs").join("book").join("src").join("generated").join("run")
}

/// Writes `text` to `path` when it differs, and prints it, so a run in CI shows what changed. Returns whether it did.
fn rewrite(path: &Path, text: &str) -> bool {
    let stale = std::fs::read_to_string(path).ok().as_deref() != Some(text);
    if stale {
        eprintln!("rewrote {}:\n{text}", path.display());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    stale
}

/// The names of the examples of the shop, sorted.
fn examples() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root().join("examples").join("shop").join("examples"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The folder the examples of the shop build into.
fn examples_target() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("book-examples")
}

/// The command of the example `name` and what it prints, as its page shows them, from its built binary.
fn output(name: &str) -> String {
    let run =
        Command::new(examples_target().join("debug").join("examples").join(name)).current_dir(root()).output().unwrap();
    assert!(run.status.success(), "example {name} failed:\n{}", String::from_utf8_lossy(&run.stderr));
    let printed = String::from_utf8(run.stdout).unwrap();
    format!("$ cargo {} {name}\n{}\n", RUN.join(" "), printed.trim_end())
}

#[test]
#[ignore = "compiles the shop"]
fn each_example_writes_the_output_that_its_page_includes() {
    let out = out_dir();
    std::fs::create_dir_all(&out).unwrap();
    let built = Command::new(env!("CARGO"))
        .args(["build", "--package", "shop", "--examples", "--quiet"])
        .current_dir(root())
        .env("CARGO_TARGET_DIR", examples_target())
        .status()
        .unwrap();
    assert!(built.success());
    let names = examples();
    let mut stale = vec![];
    for name in &names {
        if rewrite(&out.join(format!("{name}.console")), &output(name)) {
            stale.push(name.clone());
        }
    }
    for entry in std::fs::read_dir(&out).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if !names.contains(&name) {
            std::fs::remove_file(&path).unwrap();
            stale.push(name);
        }
    }
    let pages: String = std::fs::read_dir(root().join("docs").join("book").join("src"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    let unshown: Vec<&String> = names
        .iter()
        .filter(|name| !pages.contains(&format!("{{{{#include generated/run/{name}.console}}}}")))
        .collect();
    assert!(unshown.is_empty(), "no page includes the output of these examples: {unshown:?}");
    assert!(stale.is_empty(), "rewrote stale outputs in docs/book/src/generated/run: {stale:?}");
}

/// Copies the folder `from` into `to`, without its `target`.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap();
        if path.is_dir() {
            if name != "target" {
                copy_dir(&path, &to.join(name));
            }
        } else {
            std::fs::copy(&path, to.join(name)).unwrap();
        }
    }
}

/// A copy of the shop, of the runtime and of its bench helpers in a workspace of their own named `name`, with the
/// workspace settings of the repository.
fn shop_copy(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::remove_dir_all(&dir).ok();
    for crate_dir in ["honig", "examples/shop", "tests/bench-support"] {
        copy_dir(&root().join(crate_dir), &dir.join(crate_dir));
    }
    let mut manifest: toml_edit::DocumentMut =
        std::fs::read_to_string(root().join("Cargo.toml")).unwrap().parse().unwrap();
    manifest.retain(|key, _| key == "workspace");
    let workspace = manifest["workspace"].as_table_mut().unwrap();
    workspace.remove("exclude");
    workspace["members"] = toml_edit::value(toml_edit::Array::from_iter(["honig", "examples/shop"]));
    std::fs::write(dir.join("Cargo.toml"), manifest.to_string()).unwrap();
    std::fs::copy(root().join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    dir
}

/// Runs `program` with `args` in `dir`. Returns what it printed, both streams, with the paths of the copy as they are
/// in the repository.
fn printed(program: &str, args: &[&str], dir: &Path) -> String {
    let run = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", examples_target())
        .env("CARGO_TERM_COLOR", "never")
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8(run.stdout).unwrap(), String::from_utf8(run.stderr).unwrap());
    text.replace("--> src/", "--> examples/shop/src/")
}

/// Puts `change` right after the first `at` that follows `anchor` in the description of the copy.
fn change_description(shop: &Path, (anchor, at): (&str, &str), change: &str) {
    let path = shop.join("internal.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    let (head, tail) = text.split_once(anchor).unwrap();
    let tail = tail.replacen(at, &format!("{at}{change}"), 1);
    std::fs::write(&path, format!("{head}{anchor}{tail}")).unwrap();
}

/// Each error of `cargo check`: its message and the line of the shop that it points at, without the notes, the help
/// and the summary. The notes point into the standard library, so they change with each release of Rust.
fn errors(checked: &str) -> String {
    let mut blocks: Vec<Vec<&str>> = vec![];
    let mut inside = false;
    for line in checked.lines() {
        let trimmed = line.trim_start();
        if line.starts_with("error[") {
            blocks.push(vec![]);
            inside = true;
        } else if line.is_empty() || ["note:", "help:", ":::", "= "].iter().any(|start| trimmed.starts_with(start)) {
            inside = false;
        }
        if inside {
            blocks.last_mut().unwrap().push(line);
        }
    }
    for block in &mut blocks {
        while block.last().is_some_and(|line| line.trim() == "|") {
            block.pop();
        }
    }
    blocks.iter().map(|block| block.join("\n")).collect::<Vec<_>>().join("\n\n")
}

/// One change of the tutorial on a copy of the shop: what `cargo honig generate internal` and `cargo check` print.
fn after_change(shop: &Path, place: (&str, &str), change: &str) -> String {
    let manifests = root().join("docs").join("book").join("manifests").join("tutorial");
    change_description(shop, place, &std::fs::read_to_string(manifests.join(change)).unwrap());
    let generated = printed(env!("CARGO_BIN_EXE_cargo-honig"), &["generate", "internal"], shop);
    let checked = printed(env!("CARGO"), &["check", "--quiet"], shop);
    format!("$ cargo honig generate internal\n{generated}$ cargo check\n{}\n", errors(&checked))
}

#[test]
#[ignore = "compiles the shop"]
fn each_change_of_the_tutorial_writes_what_cargo_prints() {
    let shop = shop_copy("book-tutorial").join("examples").join("shop");
    let out = root().join("docs").join("book").join("src").join("generated").join("tutorial");
    let restock = after_change(&shop, ("\npaths:\n", ""), "restock.yaml");
    // The reader pastes the handler that `generate` printed into the `impl`, as the page says.
    let (_, hint) = restock.split_once("`impl api::Api`:\n").unwrap_or_else(|| panic!("no handler hint:\n{restock}"));
    let (handler, _) = hint.split_once("$ cargo check").unwrap();
    let internal = shop.join("src").join("internal.rs");
    let source = std::fs::read_to_string(&internal).unwrap();
    let impl_line = "impl api::Api for Shop {\n";
    std::fs::write(&internal, source.replacen(impl_line, &format!("{impl_line}{handler}\n\n"), 1)).unwrap();
    // And gives the new operation the cost of a write, as the page says.
    let layers = shop.join("src").join("layers.rs");
    let source = std::fs::read_to_string(&layers).unwrap();
    let writes = "        | ops::Operation::ReportStock => WRITE,";
    assert!(source.contains(writes), "layers.rs has no line `{writes}`");
    let restock_writes = "        | ops::Operation::ReportStock\n        | ops::Operation::RestockProduct => WRITE,";
    let source = source.replacen(writes, restock_writes, 1);
    std::fs::write(&layers, source).unwrap();
    let discontinued = after_change(&shop, ("operationId: getProduct\n", "      responses:\n"), "discontinued.yaml");
    let stale: Vec<&str> = [("restock", restock), ("discontinued", discontinued)]
        .into_iter()
        .filter(|(name, text)| rewrite(&out.join(format!("{name}.console")), text))
        .map(|(name, _)| name)
        .collect();
    assert!(stale.is_empty(), "rewrote stale outputs in docs/book/src/generated/tutorial: {stale:?}");
}

/// The address that the pages show: the default `--addr` of the shop.
const SHOWN_ADDR: &str = "127.0.0.1:3000";

/// The request of `tutorial-server.md`: a product whose SKU breaks the `pattern` of the description. Each pair is a
/// flag of `curl` and its value.
const CURL: [(&str, &str); 4] = [
    ("--header", "'Authorization: Bearer secret'"),
    ("--header", "'Content-Type: application/json'"),
    ("--data", r#"'{"kind": "jar", "name": "Acacia honey", "sku": "acacia"}'"#),
    ("--write-out", r"'\n%{http_code}\n'"),
];

/// The commands of `tutorial-client.md`: the token of each and the arguments of the shop after `--`.
const CLIENT: [(&str, &[&str]); 5] = [
    ("secret", &["add", "Acacia honey", "--kind", "jar", "--sku", "ACA-0001"]),
    ("secret", &["get", "0"]),
    ("secret", &["get", "7"]),
    ("invalid", &["add", "Acacia honey", "--kind", "jar"]),
    ("secret", &["add", "Acacia honey", "--kind", "jar", "--sku", "acacia"]),
];

/// `word` as the reader types it in a shell.
fn quoted(word: &str) -> String {
    if word.contains(' ') { format!("\"{word}\"") } else { word.to_owned() }
}

#[test]
#[ignore = "compiles and runs the shop"]
fn the_tutorial_writes_what_the_shop_and_curl_print() {
    use std::io::BufRead as _;
    let target = examples_target();
    let built = Command::new(env!("CARGO"))
        .args(["build", "--package", "shop", "--quiet"])
        .current_dir(root())
        .env("CARGO_TARGET_DIR", &target)
        .status()
        .unwrap();
    assert!(built.success());
    let shop = target.join("debug").join("shop");
    let mut server = Command::new(&shop)
        .args(["--addr", "127.0.0.1:0", "serve"])
        .env("SHOP_TOKEN", "secret")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(server.stdout.take().unwrap()).lines();
    let ready = lines.next().unwrap().unwrap();
    let addr = ready.strip_prefix("serving the honey shop on http://").unwrap().to_owned();
    let shown = |text: &str| text.replace(&addr, SHOWN_ADDR);
    let serve = format!("$ SHOP_TOKEN=secret cargo run --package shop -- serve\n{}\n", shown(&ready));

    let url = "/api/internal/v1/products";
    let mut curl = Command::new("curl");
    curl.args(["--silent", "--request", "POST", &format!("http://{addr}{url}")]);
    for (flag, value) in CURL {
        curl.args([flag, value.trim_matches('\'')]);
    }
    let answer = curl.output().unwrap();
    let answered = String::from_utf8(answer.stdout.clone()).unwrap();
    let error_body = pretty(answered.lines().next().unwrap());
    let mut request = format!("$ curl --request POST http://{SHOWN_ADDR}{url}");
    for (flag, value) in CURL {
        request.push_str(&format!(" \\\n    {flag} {value}"));
    }
    let request = format!("{request}\n{}\n", String::from_utf8(answer.stdout).unwrap().trim_end());
    let event: std::collections::BTreeMap<String, serde_json::Value> =
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    let event: std::collections::BTreeMap<_, _> = event.into_iter().filter(|(key, _)| key != "duration_us").collect();
    let event = serde_json::to_string_pretty(&event).unwrap() + "\n";

    let mut client = String::new();
    for (token, args) in CLIENT {
        let run = Command::new(&shop).args(["--addr", &addr]).args(args).env("SHOP_TOKEN", token).output().unwrap();
        let words: Vec<String> = args.iter().map(|word| quoted(word)).collect();
        client.push_str(&format!("$ SHOP_TOKEN={token} cargo run --package shop -- {}\n", words.join(" ")));
        let printed = format!("{}{}", String::from_utf8(run.stdout).unwrap(), String::from_utf8(run.stderr).unwrap());
        client.push_str(&format!("{}\n", shown(printed.trim_end())));
    }
    server.kill().unwrap();
    server.wait().unwrap();

    let out = root().join("docs").join("book").join("src").join("generated").join("tutorial");
    let files = [
        ("serve.console", serve),
        ("request.console", request),
        ("wide-event.json", event),
        ("error-body.json", error_body),
        ("client.console", client),
    ];
    let stale: Vec<&str> =
        files.into_iter().filter(|(name, text)| rewrite(&out.join(name), text)).map(|(name, _)| name).collect();
    assert!(stale.is_empty(), "rewrote stale outputs in docs/book/src/generated/tutorial: {stale:?}");
}

/// `json` on several lines, ending in a newline.
fn pretty(json: &str) -> String {
    serde_json::to_string_pretty(&serde_json::from_str::<serde_json::Value>(json).unwrap()).unwrap() + "\n"
}

/// The body that Honig sends by default for the request of the tutorial. A copy of the shop whose internal
/// `error_response` returns `rejection.problem()` answers it, in an example of the copy that sends the request in
/// memory. The internal API declares one error body, so its generated `Api` returns that type: the copy returns the
/// response instead. The copy builds in the target directory of the other runs, so only the shop and Honig compile
/// again.
#[test]
#[ignore = "compiles a copy of the shop"]
fn the_tutorial_writes_the_default_error_body() {
    let shop = shop_copy("book-default-error").join("examples").join("shop");
    let swaps = [
        (
            shop.join("src").join("internal.rs"),
            [
                (
                    "fn error_response(rejection: &api::RejectedRequest) -> types::Error {",
                    "fn error_response(rejection: api::RejectedRequest) -> api::Response {",
                ),
                ("types::Error::new(rejection.message())", "rejection.problem().into_response()"),
            ],
        ),
        (
            shop.join("src").join("api").join("internal").join("server.rs"),
            [
                (
                    "fn error_response(rejection: &RejectedRequest) -> super::types::Error;",
                    "fn error_response(rejection: RejectedRequest) -> ::honig::Response;",
                ),
                (
                    "|rejection| rejection.json(&A::error_response(&rejection))",
                    "|rejection| A::error_response(rejection)",
                ),
            ],
        ),
    ];
    for (file, pairs) in swaps {
        let mut source = std::fs::read_to_string(&file).unwrap();
        for (own, default) in pairs {
            assert!(source.contains(own), "{} has no `{own}`", file.display());
            source = source.replacen(own, default, 1);
        }
        std::fs::write(&file, source).unwrap();
    }
    let (_, body) = CURL[2];
    let example = format!(
        r#"//! Prints the default error body of the tutorial's request.

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {{
    let service = shop::api::internal::Server::new(shop::Shop::default()).into_service();
    let auth = format!("Bearer {{}}", shop::TOKEN);
    let headers = [("authorization", auth.as_str()), ("content-type", "application/json")];
    let req = shop::demo::request(honig::http::Method::POST, "/products", &headers, {body:?})?;
    let answer = service.handle(req).await.into_body().collect().await?;
    println!("{{}}", String::from_utf8(answer.to_vec())?);
    Ok(())
}}
"#,
        body = body.trim_matches('\'')
    );
    std::fs::write(shop.join("examples").join("default_error_body.rs"), example).unwrap();
    let answer = printed(env!("CARGO"), &["run", "--quiet", "--example", "default_error_body"], &shop);
    let out = root().join("docs").join("book").join("src").join("generated").join("tutorial");
    let path = out.join("default-error-body.json");
    assert!(!rewrite(&path, &pretty(answer.trim())), "rewrote a stale {}", path.display());
}

/// A crate of its own under the target directory with the shop's public description as `openapi.yaml`, and
/// `dependencies` as its `[dependencies]` table.
fn cli_crate(name: &str, dependencies: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("book-cli").join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let manifest = format!("[package]\nname = \"{name}\"\nedition = \"2024\"\n\n[dependencies]\n{dependencies}");
    std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    std::fs::write(dir.join("src").join("lib.rs"), "pub mod api;\n").unwrap();
    std::fs::copy(root().join("examples").join("shop").join("public.yaml"), dir.join("openapi.yaml")).unwrap();
    dir
}

/// `cargo honig <args>` in `dir`, as the reader types it, and what it prints. The version of the generator shows as
/// `x.y.z`, as on the pages.
fn honig(dir: &Path, args: &[&str]) -> String {
    let run = Command::new(env!("CARGO_BIN_EXE_cargo-honig")).args(args).current_dir(dir).output().unwrap();
    let printed = format!("{}{}", String::from_utf8(run.stdout).unwrap(), String::from_utf8(run.stderr).unwrap());
    format!("$ cargo honig {}\n{}\n", args.join(" "), printed.trim_end()).replace(env!("CARGO_PKG_VERSION"), "x.y.z")
}

/// The `honig` dependency with `features`, pinned to the version of the generator, as a reader writes it.
fn runtime(features: &str) -> String {
    format!("honig = {{ version = \"={}\", features = [{features}] }}\n", env!("CARGO_PKG_VERSION"))
}

#[test]
fn each_message_of_the_cli_that_the_book_shows_is_written_from_its_run() {
    let serde = "serde = \"1\"\nserde_json = \"1\"\n";
    let fresh = cli_crate("init", "");
    let init = honig(&fresh, &["init", "openapi.yaml"]);
    let again = honig(&fresh, &["init", "openapi.yaml"]);
    std::fs::copy(fresh.join("openapi.yaml"), fresh.join("shipping.yaml")).unwrap();
    let second = honig(&fresh, &["init", "shipping.yaml", "--module", "shipping"]);
    let in_use = |name: &str, dependencies: &str| {
        let dir = cli_crate(name, dependencies);
        honig(&dir, &["init", "openapi.yaml"]);
        dir
    };
    let without_pattern = in_use("features", &(runtime(r#""client", "server", "base64", "idn", "pkce""#) + serde));
    let features = honig(&without_pattern, &["generate"]);
    let version = honig(&in_use("version", &format!("honig = \"0.0.2\"\n{serde}")), &["generate"]);
    let missing = honig(&in_use("missing", serde), &["generate", "--check"]);
    let renamed = in_use("stale", &(runtime(r#""client", "server", "base64", "idn", "pkce", "pattern""#) + serde));
    honig(&renamed, &["generate"]);
    let description = std::fs::read_to_string(renamed.join("openapi.yaml")).unwrap();
    std::fs::write(renamed.join("openapi.yaml"), description.replace("listProducts", "listJars")).unwrap();
    let check = honig(&renamed, &["generate", "--check"]);
    let description = std::fs::read_to_string(renamed.join("openapi.yaml")).unwrap();
    std::fs::write(renamed.join("broken.yaml"), description.replacen("  version: 1.0.0\n", "", 1)).unwrap();
    let validate = honig(&renamed, &["validate", "openapi.yaml"]) + &honig(&renamed, &["validate", "broken.yaml"]);
    // The README is no page of the book, so it can't include the file: its block is rewritten instead.
    let readme = std::fs::read_to_string(root().join("README.md")).unwrap();
    let (head, tail) = readme.split_once("   ```console\n   $ cargo honig init openapi.yaml\n").unwrap();
    let (_, tail) = tail.split_once("   ```\n").unwrap();
    let indented = |line: &str| if line.is_empty() { "\n".to_owned() } else { format!("   {line}\n") };
    let block: String = init.lines().map(indented).collect();
    let readme_stale = rewrite(&root().join("README.md"), &format!("{head}   ```console\n{block}   ```\n{tail}"));
    let out = root().join("docs").join("book").join("src").join("generated").join("cli");
    let files = [
        ("init", init),
        ("init-again", again),
        ("init-module", second),
        ("generate-missing", missing),
        ("generate-features", features),
        ("generate-version", version),
        ("check", check),
        ("validate", validate),
    ];
    let stale: Vec<&str> = files
        .into_iter()
        .filter(|(name, text)| rewrite(&out.join(format!("{name}.console")), text))
        .map(|(name, _)| name)
        .collect();
    assert!(stale.is_empty(), "rewrote stale outputs in docs/book/src/generated/cli: {stale:?}");
    assert!(!readme_stale, "rewrote the output of `init` in README.md");
}
