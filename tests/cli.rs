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
const SHOP: &[&str] = &["client", "server", "base64", "idn", "pkce", "regress"];

/// Adds Honig of this checkout to the crate in `dir` with `features`, as `cargo add` would.
fn add_runtime(dir: &Path, features: &[&str]) {
    let manifest = dir.join("Cargo.toml");
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("honig");
    let features: Vec<String> = features.iter().map(|f| format!("\"{f}\"")).collect();
    let line = format!(
        "\n[dependencies]\nhonig = {{ version = \"={}\", path = {:?}, features = [{}] }}\n",
        env!("CARGO_PKG_VERSION"),
        runtime.display().to_string(),
        features.join(", ")
    );
    std::fs::write(&manifest, std::fs::read_to_string(&manifest).unwrap() + &line).unwrap();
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
    let out = run(&[args, &["--manifest", manifest.to_str().unwrap()]].concat());
    (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn init_then_generate_writes_a_module_that_check_finds_up_to_date() {
    let dir = scratch_crate("cli_init");
    let (code, out, err) = in_crate(&dir, &["init", "openapi.yaml"]);
    assert_eq!(code, Some(0), "{err}");
    let version = env!("CARGO_PKG_VERSION");
    // Each command is a line of its own, so the block pastes into a shell. The `honig` line has every feature that
    // the description needs, as `generate` asks for them below. The page `cli.md` shows this output.
    let page = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("book").join("src").join("cli.md"),
    );
    let shown = console_output(&page.unwrap(), "cargo honig init openapi.yaml").replace("x.y.z", version);
    let printed = out.replacen(dir.join("Cargo.toml").to_str().unwrap(), "Cargo.toml", 1);
    assert_eq!(printed.trim_end(), shown);
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]"), "{manifest}");
    assert!(!manifest.contains("[dependencies]"), "init adds no dependency:\n{manifest}");

    let (code, _, err) = in_crate(&dir, &["init", "openapi.yaml"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("already has [package.metadata.honig.api]"), "{err}");

    // Without the `honig` dependency `generate` writes the module and says the line that adds the dependency, as it
    // does for serde. `--check` stops: a module without its dependency does not build.
    let add = format!("cargo add honig@={version} --features {}", SHOP.join(","));
    let (code, _, err) = in_crate(&dir, &["generate", "--check"]);
    assert_eq!(code, Some(2));
    assert!(err.ends_with(&format!("is missing. Run:\n\n{add}\n")), "{err}");
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    // The dependencies come last as bare commands: the block pastes into a shell.
    let paste = format!("Run:\n\n{add}\ncargo add serde --features derive\ncargo add serde_json\n");
    assert!(err.ends_with(&paste), "{err}");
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
    let cargo = dir.join("Cargo.toml");
    let serde = "serde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    std::fs::write(&cargo, std::fs::read_to_string(&cargo).unwrap() + serde).unwrap();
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
        let features: Vec<String> = SHOP.iter().map(|f| format!("\"{f}\"")).collect();
        let base = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        let base = base.split("\n[dependencies]").next().unwrap().to_owned();
        let line = format!(
            "\n[dependencies]\nhonig = {{ path = {:?}, features = [{}] }}\n",
            path.display().to_string(),
            features.join(", ")
        );
        std::fs::write(dir.join("Cargo.toml"), base + &line).unwrap();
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
      responses: {\"200\": {description: ok, links: {next: {operationId: elsewhere}}}}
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
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    // A feature that the code needs is missing: nothing is written, and the error says the line that adds it.
    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(
        err.ends_with("lacks the features that generated code needs. Run:\n\ncargo add honig --features server\n"),
        "{err}"
    );
    assert!(!dir.join("src").join("api").exists(), "a module was written");
    std::fs::write(dir.join("Cargo.toml"), manifest.replace("[\"client\"]", "[\"client\", \"server\"]")).unwrap();
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();

    let (code, _, err) = in_crate(&dir, &["generate"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(std::fs::read_to_string(dir.join("Cargo.toml")).unwrap(), manifest, "generate edited Cargo.toml");
    assert!(err.contains("no operation has operationId `elsewhere`"), "{err}");
    assert!(err.ends_with("Run:\n\ncargo add serde --features derive\ncargo add serde_json\n"), "{err}");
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

/// The `coverage` description passes with one warning. `--deny-warnings` makes it an error: `validate` exits with 1,
/// and `generate` writes nothing, with or without `--check`.
#[test]
fn deny_warnings_fails_on_a_warning() {
    let spec = fixture("coverage.yaml");
    let spec = spec.to_str().unwrap();
    assert_eq!(run(&["validate", spec]).status.code(), Some(0));
    let denied = run(&["validate", spec, "--deny-warnings"]);
    assert_eq!(denied.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&denied.stderr).starts_with("error: /components/schemas/OneOfOverlap/oneOf"));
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

/// The two changes of the tutorial (`docs/book/manifests/tutorial`) generate in the shop's internal description: a new
/// operation, whose handler `generate` prints, and a new response.
#[test]
fn the_changes_of_the_tutorial_generate() {
    let tutorial = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("book").join("manifests").join("tutorial");
    let change = |name: &str| std::fs::read_to_string(tutorial.join(name)).unwrap();
    let internal = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("shop").join("internal.yaml");
    let text = std::fs::read_to_string(internal).unwrap();
    let (head, tail) = text.split_once("operationId: getProduct\n").unwrap();
    let tail = tail.replacen("      responses:\n", &format!("      responses:\n{}", change("discontinued.yaml")), 1);
    let text = format!("{head}operationId: getProduct\n{tail}");
    let dir = scratch_crate("book_tutorial");
    std::fs::write(dir.join("openapi.yaml"), &text).unwrap();
    assert_eq!(in_crate(&dir, &["init", "openapi.yaml", "--module", "internal"]).0, Some(0));
    below_api(&dir);
    add_runtime(&dir, &["client", "server", "oauth", "regress", "base64", "multipart"]);
    let cargo = dir.join("Cargo.toml");
    let serde = "serde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    std::fs::write(&cargo, std::fs::read_to_string(&cargo).unwrap() + serde).unwrap();
    std::fs::create_dir_all(dir.join("src").join("api")).unwrap();
    std::fs::write(dir.join("src").join("api").join("mod.rs"), "pub mod internal;\n").unwrap();
    assert_eq!(in_crate(&dir, &["generate"]).0, Some(0));
    let text = text.replacen("\npaths:\n", &format!("\npaths:\n{}", change("restock.yaml")), 1);
    std::fs::write(dir.join("openapi.yaml"), text).unwrap();
    // As the page runs it: in the directory of the crate, with no `--manifest`.
    let mut generate = Command::new(env!("CARGO_BIN_EXE_cargo-honig"));
    let generated = generate.args(["generate", "internal"]).current_dir(&dir).output().unwrap();
    let (out, err) = (String::from_utf8(generated.stdout).unwrap(), String::from_utf8(generated.stderr).unwrap());
    assert!(generated.status.success(), "{out}{err}");
    let book = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("book").join("src").join("tutorial-change.md"),
    );
    let book = book.unwrap();
    let shown = console_output(&book, "cargo honig generate internal");
    assert_eq!(shown, format!("{out}{err}").trim_end(), "the page shows other lines");
    // The first line of each compiler error on the page refers to an item that the change added.
    let quoted = |code: &str| {
        let line = book.lines().find(|line| line.starts_with(&format!("error[{code}]"))).unwrap();
        line.split('`').nth(1).unwrap().rsplit("::").next().unwrap().trim_end_matches(')').to_owned()
    };
    let api = dir.join("src").join("api").join("internal");
    let server = std::fs::read_to_string(api.join("server.rs")).unwrap();
    assert!(server.contains(&format!("fn {}(", quoted("E0046"))), "no handler of the new operation");
    let operations = std::fs::read_to_string(api.join("operations.rs")).unwrap();
    assert!(operations.contains(&format!("        {},\n", quoted("E0004"))), "no 410 answer of get_product");
    // Each error points at a line of the shop that still has the code that the page shows.
    let lines: Vec<&str> = book.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let Some(at) = line.trim_start().strip_prefix("--> ") else { continue };
        let mut parts = at.split(':');
        let (file, number) = (parts.next().unwrap(), parts.next().unwrap());
        let shown = lines[i + 2].strip_prefix(&format!("{number} |")).unwrap().trim();
        let source = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        let actual = source.lines().nth(number.parse::<usize>().unwrap() - 1).unwrap().trim();
        assert_eq!(shown, actual, "{at}");
    }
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

/// The output of the first `$ <command>` of a console block in `page`: its lines up to the next command or the end
/// of the block.
fn console_output(page: &str, command: &str) -> String {
    let after = page.split_once(&format!("$ {command}\n")).unwrap().1;
    let output = after.split("```").next().unwrap().split("\n$ ").next().unwrap();
    output.trim_end().to_owned()
}
