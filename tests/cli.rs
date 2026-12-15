//! The command line as users run it: exit codes and what each command prints.

#![expect(clippy::disallowed_methods, reason = "runs the binary and sets up its files")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-honig")).args(args).output().unwrap()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("v32").join(name)
}

/// The public description of the example shop.
fn shop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("shop").join("public.yaml")
}

#[test]
fn version_prints_the_package_and_its_version() {
    let out = run(&["--version"]);
    assert!(out.status.success());
    let expected = format!("{} {}\n", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}

/// `--help` opens with the description of the package and ends with the page of the settings in the book. The book
/// shows the same text.
#[test]
fn help_is_the_page_of_the_book() {
    let out = run(&["--help"]);
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.starts_with(&format!("cargo honig: {}\n", env!("CARGO_PKG_DESCRIPTION"))), "{help}");
    let page = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("book")
        .join("src")
        .join("generated")
        .join("cli-help.txt");
    assert_eq!(help, std::fs::read_to_string(page).unwrap());
    assert!(help.trim_end().ends_with(&format!("{}/settings.html", env!("CARGO_PKG_HOMEPAGE"))), "{help}");
}

/// The README opens with the description of the package: crates.io, `--help` and the book show one text.
#[test]
fn the_readme_opens_with_the_description() {
    let readme = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md")).unwrap();
    let lead = readme.split("<!-- ANCHOR: lead -->\n").nth(1).unwrap();
    let sentence = lead.lines().next().unwrap().to_lowercase();
    assert!(sentence.ends_with(&format!("{}.", env!("CARGO_PKG_DESCRIPTION").to_lowercase())), "{lead}");
}

#[test]
fn an_unknown_command_exits_with_2() {
    let out = run(&["frobnicate"]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("error: unrecognized subcommand 'frobnicate'"), "{err}");
}

#[test]
fn validate_accepts_a_valid_description() {
    let spec = shop();
    let out = run(&["validate", spec.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// A crate of its own under the target directory: a `Cargo.toml`, an empty `src/lib.rs` and the `shop` description.
fn scratch_crate(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), format!("[package]\nname = \"{name}\"\nedition = \"2024\"\n")).unwrap();
    std::fs::write(dir.join("src").join("lib.rs"), "").unwrap();
    std::fs::copy(shop(), dir.join("openapi.yaml")).unwrap();
    dir
}

/// `honig` features that the code generated from the public description of the example shop needs, in the order that `generate` prints them.
const SHOP: &[&str] = &["client", "server", "base64", "idn", "pkce", "pattern"];

/// Edits the `[dependencies]` of the crate in `dir` with `edit`.
fn edit_dependencies(dir: &Path, edit: impl FnOnce(&mut toml_edit::Table)) {
    let path = dir.join("Cargo.toml");
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    edit(doc.entry("dependencies").or_insert(toml_edit::table()).as_table_mut().unwrap());
    std::fs::write(&path, doc.to_string()).unwrap();
}

/// Adds `serde` and `serde_json`, which generated code needs, to `deps`.
fn add_serde(deps: &mut toml_edit::Table) {
    let mut serde = toml_edit::InlineTable::new();
    serde.insert("version", "1".into());
    serde.insert("features", std::iter::once("derive").collect::<toml_edit::Array>().into());
    deps.insert("serde", toml_edit::value(serde));
    deps.insert("serde_json", toml_edit::value("1"));
}

/// Sets the `honig` dependency of `deps` to Honig of this checkout with `features`, at `version` when there is one.
fn set_runtime(deps: &mut toml_edit::Table, path: &Path, version: Option<&str>, features: &[&str]) {
    let mut honig = toml_edit::InlineTable::new();
    if let Some(version) = version {
        honig.insert("version", format!("={version}").into());
    }
    honig.insert("path", path.display().to_string().into());
    honig.insert("features", features.iter().copied().collect::<toml_edit::Array>().into());
    deps.insert("honig", toml_edit::value(honig));
}

/// Adds Honig of this checkout with `features`, `serde` and `serde_json` to the crate in `dir`, as `cargo add` would.
fn add_runtime(dir: &Path, features: &[&str]) {
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("honig");
    edit_dependencies(dir, |deps| {
        set_runtime(deps, &runtime, Some(env!("CARGO_PKG_VERSION")), features);
        add_serde(deps);
    });
}

/// Moves the module `internal` of the crate in `dir` to `src/api/internal`, where the shop of the book has it.
fn below_api(dir: &Path) {
    let cargo = dir.join("Cargo.toml");
    let table = "[package.metadata.honig.internal]\n";
    let manifest =
        std::fs::read_to_string(&cargo).unwrap().replace(table, &format!("{table}output = \"src/api/internal\"\n"));
    std::fs::write(&cargo, manifest).unwrap();
}

fn in_crate(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let manifest = dir.join("Cargo.toml");
    let out = run(&[args, &["--manifest-path", manifest.to_str().unwrap()]].concat());
    (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn init_then_generate_writes_a_module_that_check_finds_up_to_date() {
    let dir = scratch_crate("cli_init");
    let (code, out, err) = in_crate(&dir, &["init", "openapi.yaml"]);
    assert_eq!(code, Some(0), "{err}");
    let version = env!("CARGO_PKG_VERSION");
    // The `honig` line has every feature that the description needs, as `generate` asks for them below.
    assert!(out.contains(&format!("cargo add honig@={version} --features {}\n", SHOP.join(","))), "{out}");
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]"), "{manifest}");
    assert!(!manifest.contains("[dependencies]"), "init adds no dependency:\n{manifest}");

    let (code, _, err) = in_crate(&dir, &["init", "openapi.yaml"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("already has [package.metadata.honig.api]"), "{err}");

    // Without the `honig` dependency `generate` writes the module and says the lines that add the dependencies.
    // `--check` stops: a module without its dependencies does not build.
    let add = format!("cargo add honig@={version} --features {}", SHOP.join(","));
    // The dependencies come last as bare commands: the block pastes into a shell.
    let paste = format!("\n\n{add}\ncargo add serde --features derive\ncargo add serde_json\n");
    let (code, _, err) = in_crate(&dir, &["generate", "--check"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("generated code needs these dependencies") && err.ends_with(&paste), "{err}");
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.ends_with(&format!("Run:{paste}")), "{err}");
    assert!(dir.join("src").join("api").join("mod.rs").is_file(), "generate wrote no module");
    std::fs::remove_dir_all(dir.join("src").join("api")).unwrap();
    add_runtime(&dir, SHOP);

    let (code, _, err) = in_crate(&dir, &["generate", "--check"]);
    assert_eq!(code, Some(1), "check passed before generate");
    assert!(err.contains("stale generated code in") && err.contains("run `cargo honig generate`"), "{err}");

    let (code, out, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("generated ") && out.contains(" operations, "), "{out}");
    assert!(err.contains("hint: add `pub mod api;` to src/lib.rs"), "{err}");
    assert!(dir.join("src").join("api").join("mod.rs").is_file(), "generate wrote no module");

    let (code, out, err) = in_crate(&dir, &["generate", "--check"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("up to date: "), "{out}");
}

/// `init --module` adds a module next to the first. It refuses a module that the crate has and a name that is no module.
#[test]
fn init_adds_a_second_module() {
    let dir = scratch_crate("cli_init_module");
    std::fs::copy(shop().with_file_name("internal.yaml"), dir.join("supplier.yaml")).unwrap();
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml"]).0, Some(0));
    let (code, out, err) = in_crate(&dir, &["init", "supplier.yaml", "--module", "supplier"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("added [package.metadata.honig.supplier]"), "{out}");
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    for table in [
        "[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]",
        "[package.metadata.honig.supplier]\ndescriptions = [\"supplier.yaml\"]\nclient = true\nserver = true\n",
    ] {
        assert!(manifest.contains(table), "{table} missing from:\n{manifest}");
    }

    let (code, _, err) = in_crate(&dir, &["init", "supplier.yaml", "--module", "supplier"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("Cargo.toml already has [package.metadata.honig.supplier]"), "{err}");
    for (module, problem) in [("in stock", "is not a Rust identifier"), ("client", "is a setting of one module")] {
        let (code, _, err) = in_crate(&dir, &["init", "supplier.yaml", "--module", module]);
        assert_eq!(code, Some(2));
        assert!(err.contains(&format!("`{module}` {problem}")), "{err}");
    }
    assert_eq!(std::fs::read_to_string(dir.join("Cargo.toml")).unwrap(), manifest, "a refused init wrote");

    // `generate api` still generates `supplier` for the features of the dependency: its failure names it.
    std::fs::write(dir.join("supplier.yaml"), "openapi: 3.2.0\npaths: {}\n").unwrap();
    let (code, _, err) = in_crate(&dir, &["generate", "api"]);
    assert_ne!(code, Some(0), "{err}");
    assert!(err.contains("[package.metadata.honig.supplier] does not generate"), "{err}");
}

/// After a new operation `generate` prints its handler as it pastes into the `impl`. The first `generate` prints none.
#[test]
fn generate_prints_the_handler_of_a_new_operation() {
    let dir = scratch_crate("cli_new_handler");
    let description = |extra: &str| {
        let list =
            r#""/products": {"get": {"operationId": "listProducts", "responses": {"204": {"description": "listed"}}}}"#;
        format!(
            r#"{{"openapi": "3.2.0", "info": {{"title": "Shop", "version": "1"}}, "paths": {{{list}{extra}}},
            "components": {{"securitySchemes": {{"apiKey": {{"type": "apiKey", "in": "header", "name": "X-API-Key"}}}}}}}}"#
        )
    };
    std::fs::write(dir.join("openapi.yaml"), description("")).unwrap();
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml"]).0, Some(0));
    add_runtime(&dir, &["client", "server"]);
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(!err.contains("new operation"), "{err}");

    let restock = r#", "/products/{id}/restock": {"post": {"operationId": "restockProduct", "security": [{"apiKey": []}],
        "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}],
        "responses": {"204": {"description": "restocked"}}}}"#;
    std::fs::write(dir.join("openapi.yaml"), description(restock)).unwrap();
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    let handler = "hint: add the handler of the new operation `restock_product` to your `impl api::Api`:
    async fn restock_product(
        &self,
        _req: ops::restock_product::Request<Self>,
    ) -> Result<ops::restock_product::Response, api::ApiError> {
        todo!()
    }
";
    assert!(err.contains(handler), "{err}");
    assert!(!err.contains("`list_products`"), "{err}");
}

/// The handlers that `generate` prints compile where they are pasted, with the `use` line printed above them: here in
/// a module `internal` below `src/api`, as the shop of the book has it.
#[test]
#[ignore = "compiles a crate"]
fn the_printed_handlers_compile_where_they_are_pasted() {
    let dir = scratch_crate("cli_pasted_handlers");
    let description = |paths: &str| {
        format!(r#"{{"openapi": "3.2.0", "info": {{"title": "Shop", "version": "1"}}, "paths": {{{paths}}}}}"#)
    };
    std::fs::write(dir.join("openapi.yaml"), description("")).unwrap();
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml", "--module", "internal"]).0, Some(0));
    below_api(&dir);
    add_runtime(&dir, &["client", "server"]);
    let (code, out, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{out}{err}");

    let paths = r#""/products": {"get": {"operationId": "listProducts", "responses": {"204": {"description": "listed"}}}},
        "/products/{id}/restock": {"post": {"operationId": "restockProduct",
        "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}],
        "responses": {"204": {"description": "restocked"}}}}"#;
    std::fs::write(dir.join("openapi.yaml"), description(paths)).unwrap();
    let (code, out, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{out}{err}");
    let imports = err.lines().find_map(|line| line.strip_prefix("hint: the handlers below need `")).unwrap_or_default();
    let handlers: Vec<&str> = err.split("hint: add the handler of the new operation ").skip(1).collect();
    assert_eq!(handlers.len(), 2, "{err}");
    let methods: Vec<&str> = (handlers.iter())
        .map(|h| h.split_once(":\n").unwrap().1.split("\nhint: ").next().unwrap().trim_end())
        .collect();
    let server = format!(
        "{}\n\npub struct Shop;\n\nimpl api::Api for Shop {{\n{}\n}}\n",
        imports.trim_end_matches('`'),
        methods.join("\n\n")
    );
    std::fs::write(dir.join("src").join("server.rs"), server).unwrap();
    std::fs::write(dir.join("src").join("lib.rs"), "pub mod api {\n    pub mod internal;\n}\npub mod server;\n")
        .unwrap();
    let check = Command::new(env!("CARGO"))
        .args(["check", "--quiet"])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("pasted-handlers-target"))
        .env("RUSTFLAGS", "-D warnings")
        .output()
        .unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));
}

/// A path dependency on Honig without a version is the Honig at that path: its own version must be the generator's.
#[test]
fn a_path_dependency_counts_with_the_version_at_its_path() {
    let dir = scratch_crate("cli_path_dependency");
    in_crate(&dir, &["init", "openapi.yaml"]);
    let local = |path: &Path| {
        edit_dependencies(&dir, |deps| {
            set_runtime(deps, path, None, SHOP);
            add_serde(deps);
        });
    };
    local(&Path::new(env!("CARGO_MANIFEST_DIR")).join("honig"));
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");

    let other = dir.join("old-honig");
    std::fs::create_dir_all(other.join("src")).unwrap();
    std::fs::write(other.join("src").join("lib.rs"), "").unwrap();
    let features: String = SHOP.iter().map(|f| format!("{f} = []\n")).collect();
    let manifest =
        format!("[package]\nname = \"honig\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[features]\n{features}");
    std::fs::write(other.join("Cargo.toml"), manifest).unwrap();
    local(&other);
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(2), "{err}");
    let version = env!("CARGO_PKG_VERSION");
    assert!(err.contains(&format!("at its `path` is `0.0.1`, generated code needs `={version}`")), "{err}");
}

#[test]
fn quiet_prints_no_progress_and_no_hints() {
    let dir = scratch_crate("cli_quiet");
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml", "--quiet"]), (Some(0), String::new(), String::new()));
    add_runtime(&dir, SHOP);
    assert_eq!(in_crate(&dir, &["generate", "--quiet"]), (Some(0), String::new(), String::new()));
    assert_eq!(in_crate(&dir, &["generate", "--check", "--quiet"]), (Some(0), String::new(), String::new()));
}

#[test]
fn check_finds_a_module_file_edited_after_generate() {
    let dir = scratch_crate("cli_edited");
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml"]).0, Some(0));
    add_runtime(&dir, SHOP);
    assert_eq!(in_crate(&dir, &["generate"]).0, Some(0));
    let types = dir.join("src").join("api").join("types.rs");
    let text = std::fs::read_to_string(&types).unwrap();
    std::fs::write(&types, text + "\npub struct Extra;\n").unwrap();
    let (code, _, err) = in_crate(&dir, &["generate", "api", "--check"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("types.rs"), "{err}");
}

#[test]
fn validate_takes_a_module_or_every_module_of_the_manifest() {
    let dir = scratch_crate("cli_validate");
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml"]).0, Some(0));
    for args in [&["validate"][..], &["validate", "api"]] {
        let (code, out, err) = in_crate(&dir, args);
        assert_eq!(code, Some(0), "{args:?}: {err}");
        assert!(out.starts_with("ok: ") && out.trim_end().ends_with("openapi.yaml"), "{args:?}: {out}");
    }
    std::fs::write(dir.join("openapi.yaml"), "openapi: 3.2.0\npaths: {}\n").unwrap();
    let (code, out, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(1), "an invalid description passed: {out}");
    assert!(err.contains("error"), "{err}");
}

#[test]
fn a_workspace_generates_its_members_and_names_a_missing_one() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_workspace");
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"member\"]\nresolver = \"3\"\n").unwrap();
    let member = scratch_crate("cli_workspace_member");
    std::fs::rename(&member, root.join("member")).unwrap();
    let member = root.join("member");
    assert_eq!(in_crate(&member, &["init", "openapi.yaml"]).0, Some(0));
    add_runtime(&member, SHOP);

    let (code, _, err) = in_crate(&root, &["generate", "--package", "nope"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("has no member `nope` with [package.metadata.honig.*]"), "{err}");
    let (code, _, err) = in_crate(&root, &["generate", "other"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("has no member with the module `other`"), "{err}");

    assert_eq!(in_crate(&root, &["generate", "--check"]).0, Some(1));
    let (code, _, err) = in_crate(&root, &["generate", "--package", "cli_workspace_member"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(member.join("src").join("api").join("mod.rs").is_file());
    assert_eq!(in_crate(&root, &["generate", "api", "--check"]).0, Some(0));
}

/// A description with a warning: a link to an operation that no file of it describes.
const WITH_WARNING: &str = "openapi: 3.2.0
info: {title: t, version: \"1\"}
paths:
  /a:
    get:
      operationId: one
      responses:
        \"200\":
          description: ok
          links: {next: {operationId: elsewhere}}
          content: {application/json: {schema: {type: object, properties: {sku: {type: string}}}}}
";

/// Two path templates that differ only in their parameter names: an error in the description.
const SAME_TEMPLATE: &str = "openapi: 3.2.0
info: {title: t, version: \"1\"}
paths:
  /a/{x}:
    parameters: [{name: x, in: path, required: true, schema: {type: string}}]
    get: {operationId: one, responses: {\"204\": {description: ok}}}
  /a/{y}:
    parameters: [{name: y, in: path, required: true, schema: {type: string}}]
    get: {operationId: two, responses: {\"204\": {description: ok}}}
";

#[test]
fn generate_reports_errors_warnings_and_hints_and_never_edits_the_manifest() {
    let dir = scratch_crate("cli_hints");
    std::fs::write(dir.join("openapi.yaml"), WITH_WARNING).unwrap();
    std::fs::write(dir.join("src").join("lib.rs"), "pub mod api;\n").unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"cli_hints\"\nedition = \"2024\"\n\n[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]\n",
    )
    .unwrap();
    add_runtime(&dir, &["client"]);
    edit_dependencies(&dir, |deps| {
        deps.remove("serde");
        deps.remove("serde_json");
    });
    // A feature and serde are missing: nothing is written, as the build would bury the cause under thousands of errors,
    // and the error says every line that adds them.
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("generated code needs these dependencies"), "{err}");
    // Typed JSON needs no `serde_json` in generated code: only what the code refers to is asked for.
    let lines = "\n\ncargo add honig --features server\ncargo add serde --features derive\n";
    assert!(err.ends_with(lines), "{err}");
    assert!(!dir.join("src").join("api").exists(), "a module was written");
    add_runtime(&dir, &["client", "server"]);
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();

    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(std::fs::read_to_string(dir.join("Cargo.toml")).unwrap(), manifest, "generate edited Cargo.toml");
    assert!(err.contains("no operation has operationId `elsewhere`"), "{err}");
    assert!(!err.contains("pub mod api"), "src/lib.rs declares the module:\n{err}");

    let (code, out, err) = in_crate(&dir, &["generate", "--quiet"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(!err.contains("warning:") && !err.contains("hint:"), "{err}");

    // An error in the description fails `generate` and leaves the module as it was.
    let module = std::fs::read_to_string(dir.join("src").join("api").join("operations.rs")).unwrap();
    std::fs::write(dir.join("openapi.yaml"), SAME_TEMPLATE).unwrap();
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("are the same templated path"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.join("src").join("api").join("operations.rs")).unwrap(), module);
}

#[test]
fn generate_names_a_package_or_output_that_does_not_fit() {
    let dir = scratch_crate("cli_misfit");
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml"]).0, Some(0));
    add_runtime(&dir, SHOP);
    let (code, _, err) = in_crate(&dir, &["generate", "--package", "other"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("is `cli_misfit`, not `other`"), "{err}");
    assert_eq!(in_crate(&dir, &["generate", "--check", "--package", "cli_misfit"]).0, Some(1), "its own name is fine");

    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    let twice =
        manifest + "\n[package.metadata.honig.again]\ndescriptions = [\"openapi.yaml\"]\noutput = \"src/api\"\n";
    std::fs::write(dir.join("Cargo.toml"), twice).unwrap();
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("Give each module its own `output`"), "{err}");
}

/// A diagnostic shows its line of the description with a `^` under its column, then where the line is. Output that is
/// no terminal gets no color.
#[test]
fn a_diagnostic_shows_its_line_with_a_mark_under_the_column() {
    let dir = scratch_crate("cli_rendered");
    let path = dir.join("broken.yaml");
    let description = "openapi: 3.1.0\ninfo: {title: Shop, version: '1'}\npaths: {}\ncomponents:\n  schemas:\n    \
                       Price: {type: number, minimum: [}\n";
    std::fs::write(&path, description).unwrap();
    let out = run(&["validate", path.to_str().unwrap()]);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("error: invalid YAML: mismatched bracket"), "{err}");
    assert!(err.contains(&format!(" --> {}:6:36\n", path.display())), "{err}");
    let mark = format!("  | {}^\n", " ".repeat(35));
    assert!(err.contains(&format!("6 |     Price: {{type: number, minimum: [}}\n{mark}")), "{err}");
    assert!(!err.contains('\u{1b}'), "{err}");
}

/// A line too long to read, such as a description that is JSON on one line, is left out: the diagnostic shows its
/// place and pointer.
#[test]
fn a_diagnostic_on_a_long_line_shows_its_pointer() {
    let dir = scratch_crate("cli_long_line");
    let path = dir.join("shop.json");
    let description = serde_json::json!({
        "openapi": "3.1.0",
        "info": {"title": "Shop", "version": "1", "description": "Honey and candles. ".repeat(60)},
        "paths": {},
        "components": {"schemas": {"Jar": {"type": "integer", "minimum": 10, "maximum": 5}}}
    });
    std::fs::write(&path, description.to_string()).unwrap();
    let err = String::from_utf8(run(&["validate", path.to_str().unwrap()]).stderr).unwrap();
    assert!(err.contains(&format!("= note: at {}:1: /components/schemas/Jar\n", path.display())), "{err}");
    assert!(!err.contains("Honey and candles"), "{err}");
}

/// The `coverage` description passes with one warning. `--deny-warnings` makes it an error: `validate` exits with 1,
/// and `generate` writes nothing, with or without `--check`.
#[test]
fn deny_warnings_fails_on_a_warning() {
    let spec = fixture("coverage.yaml");
    let spec = spec.to_str().unwrap();
    assert_eq!(run(&["validate", spec]).status.code(), Some(0));
    let denied = run(&["validate", spec, "--deny-warnings"]);
    assert_eq!(denied.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&denied.stderr);
    let at = format!("--> {spec}:");
    assert!(stderr.starts_with("error: ") && stderr.contains(&at), "{stderr}");
    assert!(stderr.contains(" /components/schemas/OneOfOverlap/oneOf\n"), "{stderr}");
    let dir = scratch_crate("cli_deny_warnings");
    std::fs::copy(fixture("coverage.yaml"), dir.join("openapi.yaml")).unwrap();
    in_crate(&dir, &["init", "openapi.yaml"]);
    add_runtime(&dir, &[SHOP, &["base64", "multipart"]].concat());
    for args in [&["generate", "--deny-warnings"][..], &["generate", "--check", "--deny-warnings"]] {
        let (code, _, err) = in_crate(&dir, args);
        assert_eq!(code, Some(1), "{args:?}: {err}");
        assert!(err.starts_with("error: "), "{args:?}: {err}");
    }
    assert!(!dir.join("src").join("api").exists(), "nothing written");
    assert_eq!(in_crate(&dir, &["generate"]).0, Some(0), "a warning alone writes the module");
}

/// Each manifest of the book (`docs/book/manifests`) generates with no warning, with the shop's description at each of its paths.
#[test]
fn the_manifests_of_the_book_generate() {
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("book").join("manifests");
    let mut manifests: Vec<PathBuf> = std::fs::read_dir(&book)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    manifests.sort();
    for manifest in manifests {
        let name = manifest.file_stem().unwrap().to_str().unwrap();
        let dir = scratch_crate(&format!("book_{name}"));
        let text = std::fs::read_to_string(&manifest).unwrap();
        let settings: toml_edit::DocumentMut = text.parse().unwrap();
        for (_, module) in settings["package"]["metadata"]["honig"].as_table().unwrap() {
            let paths = |key: &str| {
                module
                    .get(key)
                    .and_then(toml_edit::Item::as_array)
                    .into_iter()
                    .flatten()
                    .map(|path| dir.join(path.as_str().unwrap().replace('*', "orders")))
            };
            for path in paths("descriptions") {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::copy(shop(), path).unwrap();
            }
            for path in paths("overlays") {
                std::fs::copy(book.join(path.file_name().unwrap()), path).unwrap();
            }
        }
        let cargo = dir.join("Cargo.toml");
        std::fs::write(&cargo, std::fs::read_to_string(&cargo).unwrap() + "\n" + &text).unwrap();
        add_runtime(&dir, SHOP);
        let (code, out, err) = in_crate(&dir, &["generate"]);
        assert_eq!(code, Some(0), "{name}: {out}{err}");
        assert!(!err.contains("warning"), "{name}: {err}");
    }
}
