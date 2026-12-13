//! the `honig` dependency in the target crate's `Cargo.toml`.
//!
//! Generated code needs Honig at exactly the version of the generator (`=x.y.z`) with the features that it
//! calls. The dependency is yours: `generate` stops and ends its message with the `cargo add` line that fixes it. A crate without
//! the dependency gets its modules and that line as a hint. `generate --check` stops for it too.

use crate::emit::rust::RUNTIME_VERSION;
use crate::emit::rust::needs::CRATES;
use crate::error::Error;
use crate::settings::{FEATURES, Manifest, RUNTIME};

/// Checks that the crate has every dependency that generated code needs ([`missing_dependencies`]).
///
/// # Errors
/// The crate requires another version of Honig, or it lacks a dependency or a feature: the error says the `cargo add`
/// lines that fix it.
pub(crate) fn check_dependencies(manifest: &Manifest, needed: &[&str], crates: &[&str]) -> Result<(), Error> {
    let lines = missing_dependencies(manifest, needed, crates)?;
    if lines.is_empty() { Ok(()) } else { Err(Error::Dependencies(lines.join("\n"))) }
}

/// Returns the `cargo add` line of each dependency that generated code needs and the crate lacks: Honig at the version
/// of the generator with every feature in `needed`, then each of [`CRATES`] that `crates` lists.
///
/// # Errors
/// The crate requires another version of Honig.
pub(crate) fn missing_dependencies(
    manifest: &Manifest,
    needed: &[&str],
    crates: &[&str],
) -> Result<Vec<String>, Error> {
    let mut lines: Vec<String> = runtime_line(manifest, needed)?.into_iter().collect();
    let missing = CRATES.into_iter().filter(|(dep, _)| crates.contains(dep) && !manifest.has_dependency(dep));
    lines.extend(missing.map(|(dep, features)| cargo_add(dep, None, features)));
    Ok(lines)
}

/// Returns the `cargo add` line of Honig when the crate lacks it or a feature in `needed`.
///
/// # Errors
/// The crate requires another version of Honig.
fn runtime_line(manifest: &Manifest, needed: &[&str]) -> Result<Option<String>, Error> {
    let needed = in_order(needed);
    let version = format!("={RUNTIME_VERSION}");
    let Some(dep) = manifest.runtime() else {
        return Ok(Some(add_line(&needed)));
    };
    // A path dependency without a version is the Honig at that path: its own version counts.
    let local = dep.req == "*" && dep.local.is_some();
    if let Some(found) = dep.local.as_deref().filter(|v| local && *v != RUNTIME_VERSION) {
        return Err(Error::Runtime(format!(
            "at its `path` is `{found}`, generated code needs `{version}`. Point `path` at honig {RUNTIME_VERSION}"
        )));
    }
    if !local && !pins(&dep.req) {
        let fix = if manifest.inherits(&dep.name) {
            format!("Set `{RUNTIME} = \"{version}\"` in [workspace.dependencies]")
        } else {
            format!("Run:\n\n{}", cargo_add(RUNTIME, Some(&version), &[]))
        };
        return Err(Error::Runtime(format!("requires `{}`, generated code needs `{version}`. {fix}", dep.req)));
    }
    let missing: Vec<&str> = needed.iter().copied().filter(|f| !dep.features.iter().any(|d| d == f)).collect();
    Ok((!missing.is_empty()).then(|| cargo_add(RUNTIME, None, &missing)))
}

/// Does the requirement `req` admit the version of the generator and no other? `=x.y.z` does. So does a caret on a
/// `0.0.z` version, which Cargo reads as that version alone: `0.0.3` and `^0.0.3`, as `cargo add` writes them.
fn pins(req: &str) -> bool {
    let req = req.trim();
    let exact = req.strip_prefix('=').map(str::trim) == Some(RUNTIME_VERSION);
    let caret = RUNTIME_VERSION.starts_with("0.0.") && req.strip_prefix('^').unwrap_or(req).trim() == RUNTIME_VERSION;
    exact || caret
}

/// Returns `needed` in the order of Honig's `[features]`, whatever order the modules found them in.
fn in_order<'f>(needed: &[&'f str]) -> Vec<&'f str> {
    FEATURES.iter().map(|(name, _)| *name).filter(|name| needed.contains(name)).collect()
}

/// Returns the `cargo add` line of Honig at the version of the generator with the features in `needed`.
pub(crate) fn add_line(needed: &[&str]) -> String {
    cargo_add(RUNTIME, Some(&format!("={RUNTIME_VERSION}")), &in_order(needed))
}

/// Returns the `cargo add` line of `krate`, at the requirement `version` when there is one, with `features`.
pub(crate) fn cargo_add(krate: &str, version: Option<&str>, features: &[&str]) -> String {
    let version = version.map(|v| format!("@{v}")).unwrap_or_default();
    let features = if features.is_empty() { String::new() } else { format!(" --features {}", features.join(",")) };
    format!("cargo add {krate}{version}{features}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The error of [`check_dependencies`] as text, with serde declared. `None` when the dependencies fit.
    fn check(deps: &str, needed: &[&str]) -> Option<String> {
        let serde = "serde = \"1\"\nserde_json = \"1\"\n";
        let manifest = Manifest::parse(&format!("[package]\nname = \"x\"\n\n[dependencies]\n{serde}{deps}")).unwrap();
        check_dependencies(&manifest, needed, &["serde", "serde_json"]).err().map(|e| e.to_string())
    }

    #[test]
    fn the_runtime_needs_the_version_of_the_generator_and_the_needed_features() {
        let pinned =
            |features: &str| format!("honig = {{ version = \"={RUNTIME_VERSION}\", features = [{features}] }}");
        assert_eq!(check(&pinned("\"client\", \"simd\""), &["client"]), None, "more features are yours");
        assert_eq!(
            check(&pinned("\"client\""), &["xml", "server", "client"]).unwrap(),
            "Cargo.toml: generated code needs these dependencies. Run:\n\ncargo add honig --features server,xml"
        );
        assert_eq!(
            check("honig = \"0.0.1\"", &[]).unwrap(),
            format!(
                "Cargo.toml: the honig dependency requires `0.0.1`, generated code needs `={RUNTIME_VERSION}`. \
                 Run:\n\ncargo add honig@={RUNTIME_VERSION}"
            )
        );
        assert_eq!(
            check("", &["client", "server"]).unwrap(),
            format!(
                "Cargo.toml: generated code needs these dependencies. Run:\n\ncargo add honig@={RUNTIME_VERSION} \
                 --features client,server"
            )
        );
        assert!(check("honig = { workspace = true }", &[]).unwrap().contains("in [workspace.dependencies]"));
        // `cargo add` writes a caret: on a `0.0.z` version Cargo reads it as that version alone.
        assert_eq!(check(&format!("honig = \"{RUNTIME_VERSION}\""), &[]), None);
        assert_eq!(check(&format!("honig = \"^{RUNTIME_VERSION}\""), &[]), None);
        assert!(check(&format!("honig = \"~{RUNTIME_VERSION}\""), &[]).is_some(), "a tilde admits later patches");
        let renamed =
            format!("rt = {{ package = \"honig\", version = \"={RUNTIME_VERSION}\", features = [\"client\"] }}");
        assert_eq!(check(&renamed, &["client"]), None, "a renamed dependency counts");
    }

    #[test]
    fn every_missing_dependency_gets_its_cargo_add_line() {
        let lines = |deps: &str, crates: &[&str]| {
            let manifest = Manifest::parse(&format!("[dependencies]\n{deps}")).unwrap();
            missing_dependencies(&manifest, &["client"], crates).unwrap()
        };
        let runtime = format!("cargo add honig@={RUNTIME_VERSION} --features client");
        let both = ["serde", "serde_json"];
        assert_eq!(lines("", &both), [runtime.as_str(), "cargo add serde --features derive", "cargo add serde_json"]);
        assert_eq!(lines("", &["serde"]), [runtime.as_str(), "cargo add serde --features derive"], "code without JSON");
        let all = format!("honig = \"={RUNTIME_VERSION}\"\nserde = \"1\"\nserde_json = \"1\"\n");
        assert_eq!(lines(&all, &both), ["cargo add honig --features client"]);
    }

    #[test]
    fn a_cargo_add_line_has_the_version_and_the_features_when_there_are_any() {
        assert_eq!(cargo_add("serde_json", None, &[]), "cargo add serde_json");
        let pinned = cargo_add("honig", Some("=1.2.3"), &["client", "xml"]);
        assert_eq!(pinned, "cargo add honig@=1.2.3 --features client,xml");
    }
}
