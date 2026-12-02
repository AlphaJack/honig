//! Descriptions for integration tests built as JSON values and written with
//! `serde_json`. No description is assembled from strings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// A minimal description with `paths` and `components` filled in.
pub(crate) fn spec(version: &str, paths: &Value, components: &Value) -> Value {
    json!({
        "openapi": version,
        "info": {"title": "t", "version": "1"},
        "paths": paths,
        "components": components,
    })
}

/// An empty directory of its own for `test`. The test name keeps two tests of one run apart and the process id
/// two runs.
pub(crate) fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("honig-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// Writes `doc` as `openapi.json` and each extra file as JSON into a directory of its own. Returns the path of the
/// description.
pub(crate) fn write(test: &str, doc: &Value, files: &[(&str, &Value)]) -> PathBuf {
    let dir = scratch(test);
    for (name, v) in files {
        std::fs::write(dir.join(name), serde_json::to_vec_pretty(v).expect("serializes")).expect("writes");
    }
    let path = dir.join("openapi.json");
    std::fs::write(&path, serde_json::to_vec_pretty(doc).expect("serializes")).expect("writes");
    path
}

/// Files that the generator reads from memory, as it reads them from disk.
pub(crate) struct Memory(BTreeMap<PathBuf, String>);

impl Memory {
    /// The folder of the files: it exists nowhere, so nothing reads past the map.
    pub(crate) const DIR: &str = "/memory";

    /// `doc` as `openapi.json` and each extra file as JSON. Returns the files and the path of the description.
    pub(crate) fn new(doc: &Value, files: &[(&str, &Value)]) -> (Self, PathBuf) {
        let dir = Path::new(Self::DIR);
        let mut map: BTreeMap<PathBuf, String> =
            files.iter().map(|(name, v)| (dir.join(name), v.to_string())).collect();
        let path = dir.join("openapi.json");
        map.insert(path.clone(), doc.to_string());
        (Self(map), path)
    }

    /// Returns the text of `path`, as `crate::disk::read` would.
    pub(crate) fn read(&self, path: &Path) -> Result<String, crate::error::Error> {
        self.0.get(path).cloned().ok_or_else(|| crate::error::Error::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"),
        })
    }
}

/// The IR of `doc` and its diagnostics as `pointer: message`.
pub(crate) fn build(doc: &Value, files: &[(&str, &Value)]) -> (crate::ir::Api, Vec<String>) {
    let (memory, path) = Memory::new(doc, files);
    let loaded = crate::load::load_paths_with(&[path], &[], &|p| memory.read(p));
    let mut diags = loaded.diagnostics.clone();
    let from_v20 = loaded.source == Some(crate::version::Version::V20);
    let opts = crate::emit::Options::default();
    let api = crate::generate::build_ir(&loaded.doc().expect("loads"), from_v20, &opts, &mut diags);
    let messages = diags.iter().map(|d| format!("{}: {}", d.pointer, d.message)).collect();
    (api, messages)
}

/// The generated files of `doc`.
pub(crate) fn generate(doc: &Value, opts: &crate::emit::Options) -> Vec<(String, String)> {
    try_generate(doc, opts).expect("generates").files
}

/// Generates `doc`, or the diagnostics that stopped it.
pub(crate) fn try_generate(
    doc: &Value,
    opts: &crate::emit::Options,
) -> Result<crate::generate::Generated, crate::diag::Diagnostics> {
    let (memory, path) = Memory::new(doc, &[]);
    crate::generate::generate_from(&[path], opts, &|p| memory.read(p))
}

/// One generated file by name.
pub(crate) fn file<'a>(files: &'a [(String, String)], name: &str) -> &'a str {
    files.iter().find(|(n, _)| n.ends_with(name)).map_or_else(|| panic!("no {name}"), |(_, t)| t.as_str())
}

/// Returns `manifest` with Honig at the version of the generator and the features that `generated` needs and
/// that pick the types of `libs`, as a user lists them.
pub(crate) fn with_runtime(
    manifest: &str,
    generated: &crate::generate::Generated,
    libs: &crate::settings::FormatLibs,
    extra: &[&str],
) -> String {
    let types = [("uuid", libs.uuid), ("url", libs.url), ("ipnet", libs.ipnet), ("jiff", libs.jiff)];
    let mut features: Vec<&str> = generated.runtime_features.clone();
    features.extend(types.into_iter().filter(|(_, on)| *on).map(|(f, _)| f));
    features.extend(extra);
    let mut doc: toml_edit::DocumentMut = manifest.parse().unwrap();
    let mut dep = toml_edit::InlineTable::new();
    dep.insert("version", format!("={}", crate::emit::rust::RUNTIME_VERSION).into());
    dep.insert("features", features.into_iter().collect::<toml_edit::Array>().into());
    doc["dependencies"]["honig"] = toml_edit::value(dep);
    doc.to_string()
}

/// Points the crate whose manifest is at `manifest` at Honig of this checkout next to the pinned version.
/// Otherwise generated crates get Honig from crates.io.
pub(crate) fn use_local_runtime(manifest: &Path) {
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(manifest).unwrap().parse().unwrap();
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("honig");
    doc["dependencies"]["honig"]["path"] = toml_edit::value(runtime.display().to_string());
    std::fs::write(manifest, doc.to_string()).unwrap();
}

/// `tests/fixtures`: descriptions generated as the modules of `tests/e2e`.
pub(crate) fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

/// `Cargo.toml` for a standalone crate around the generated module.
fn crate_manifest(name: &str, spec_file: &str) -> String {
    format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
doctest = false

[dependencies]
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"
# Optional adapters: each feature also turns on the adapter of honig.
reqwest = {{ version = "0.13", optional = true, default-features = false, features = ["rustls"] }}
axum = {{ version = "0.8", optional = true, default-features = false, features = ["http1", "tokio"] }}

[features]
reqwest = ["dep:reqwest", "honig/reqwest"]
axum = ["dep:axum", "honig/axum"]

[package.metadata.honig.api]
descriptions = ["{spec_file}"]
output = "src/api"
formats = {{}}
"#
    )
}

/// Writes a crate in `dir` around the module generated from `spec`, which lies in `dir`. The fuzz test builds these.
pub(crate) fn new_crate(spec: &Path, dir: &Path, name: &str, opts: &crate::emit::Options) {
    let spec_file = spec.file_name().unwrap().to_str().unwrap();
    let manifest = crate_manifest(name, spec_file);
    let generated = crate::generate::generate(spec, opts).unwrap_or_else(|d| panic!("{name}: {:?}", d.0));
    let manifest = with_runtime(&manifest, &generated, &opts.rust.libs, &[]);
    std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src").join("lib.rs"), "pub mod api;\npub use api::*;\n").unwrap();
    crate::disk::write_module(
        &dir.join("src").join("api"),
        &dir.join("src").join("api").join("mod.rs"),
        &generated.files,
    )
    .unwrap();
}
