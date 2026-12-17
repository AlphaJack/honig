//! The `Cargo.toml` of a crate as cargo resolves it: its dependencies, their features and its workspace.

use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, TableLike};

use super::RUNTIME;
use crate::error::Error;

/// A crate's `Cargo.toml` as cargo resolves it (`cargo metadata`): its name, its dependencies with the features that
/// `workspace = true` inherits, its targets and its workspace. Its `[package.metadata.honig.*]` tables are parsed as
/// written, so a message can point to the table and the key.
#[derive(Debug, Clone, Default)]
pub(crate) struct Manifest {
    doc: DocumentMut,
    /// `None` for a virtual workspace manifest.
    name: Option<String>,
    /// `[dependencies]` and the `[target.<cfg>.dependencies]` tables, not the dev or build ones.
    deps: Vec<Dependency>,
    /// The package has a library target.
    lib: bool,
    /// The manifests of the workspace members when this is a virtual workspace manifest.
    members: Option<Vec<PathBuf>>,
}

/// One dependency as cargo sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Dependency {
    /// The name as written: the key of its entry.
    pub name: String,
    /// The package: the name unless `package = "..."` renames it.
    pub package: String,
    /// Its `features`, with those of the workspace entry under `workspace = true`.
    pub features: Vec<String>,
    /// Its version requirement, such as `=0.0.3`. `*` without one.
    pub req: String,
    /// The version of the package at its `path`, for a path dependency on `honig`.
    pub local: Option<String>,
}

/// Returns the version of the package whose manifest is at `path`, as cargo resolves it (`version.workspace = true`).
///
/// # Errors
/// Cargo cannot read the manifest.
fn local_version(path: &Path) -> Result<String, Error> {
    let metadata = crate::disk::cargo_metadata(path)?;
    let here = crate::disk::canonical(path.to_path_buf());
    let package = metadata
        .packages
        .iter()
        .find(|p| crate::disk::canonical(p.manifest_path.clone().into_std_path_buf()) == here)
        .ok_or_else(|| Error::Metadata { path: path.to_path_buf(), message: "is no package".to_owned() })?;
    Ok(package.version.to_string())
}

impl Manifest {
    /// Returns the manifest at `path`, as `cargo metadata` resolves it in its workspace.
    ///
    /// # Errors
    /// The manifest cannot be opened, is not valid TOML, or cargo rejects it.
    pub(crate) fn load(path: &Path) -> Result<Self, Error> {
        let doc: DocumentMut = crate::disk::read(path)?.parse()?;
        let metadata = crate::disk::cargo_metadata(path)?;
        let here = crate::disk::canonical(path.to_path_buf());
        let manifest_of =
            |p: &cargo_metadata::Package| crate::disk::canonical(p.manifest_path.clone().into_std_path_buf());
        let Some(package) = metadata.packages.iter().find(|p| manifest_of(p) == here) else {
            let members = metadata
                .workspace_packages()
                .into_iter()
                .map(|p| p.manifest_path.clone().into_std_path_buf())
                .collect();
            return Ok(Self { members: Some(members), ..Self::default() });
        };
        let mut deps = vec![];
        for d in package.dependencies.iter().filter(|d| d.kind == cargo_metadata::DependencyKind::Normal) {
            let local = match &d.path {
                Some(dir) if d.name == RUNTIME => Some(local_version(&dir.join("Cargo.toml").into_std_path_buf())?),
                Some(_) | None => None,
            };
            deps.push(Dependency {
                name: d.rename.clone().unwrap_or_else(|| d.name.clone()),
                package: d.name.clone(),
                features: d.features.clone(),
                req: d.req.to_string(),
                local,
            });
        }
        Ok(Self {
            doc,
            name: Some(package.name.to_string()),
            deps,
            lib: package.targets.iter().any(cargo_metadata::Target::is_lib),
            members: None,
        })
    }

    /// `text` alone: its own `[dependencies]` and target dependency tables, no workspace. Tests and the playground
    /// build manifests so.
    pub(crate) fn parse(text: &str) -> Result<Self, Error> {
        let doc: DocumentMut = text.parse()?;
        let targets = doc.get("target").and_then(Item::as_table_like).into_iter().flat_map(|t| t.iter());
        let tables = std::iter::once(doc.get("dependencies")).chain(targets.map(|(_, t)| t.get("dependencies")));
        let mut deps = vec![];
        for table in tables.flatten().filter_map(Item::as_table_like) {
            for (name, item) in table.iter() {
                let entry = item.as_table_like();
                deps.push(Dependency {
                    name: name.to_owned(),
                    package: entry.and_then(|e| e.get("package")?.as_str()).unwrap_or(name).to_owned(),
                    features: string_array(entry.and_then(|e| e.get("features"))).unwrap_or_default(),
                    req: item.as_str().or_else(|| entry?.get("version")?.as_str()).unwrap_or("*").to_owned(),
                    local: None,
                });
            }
        }
        let name = doc.get("package").and_then(|p| p.get("name")?.as_str()).map(str::to_owned);
        Ok(Self { lib: doc.contains_key("lib"), doc, name, deps, ..Self::default() })
    }

    /// Returns the name of the package. `None` for a virtual workspace manifest.
    pub(crate) fn package_name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the manifests of the workspace members when this is a virtual workspace manifest, as cargo lists them.
    /// `None` for the manifest of a package.
    pub(crate) fn members(&self) -> Option<&[PathBuf]> {
        self.members.as_deref()
    }

    /// Returns whether the package has a library target.
    pub(crate) fn has_lib(&self) -> bool {
        self.lib
    }

    /// Returns `[package.metadata.honig]` when there is one.
    pub(crate) fn table(&self) -> Option<&dyn TableLike> {
        self.doc.get("package")?.get("metadata")?.get("honig")?.as_table_like()
    }

    /// Returns the dependency written as `name`.
    pub(crate) fn dependency(&self, name: &str) -> Option<&Dependency> {
        self.deps.iter().find(|d| d.name == name)
    }

    /// Returns the names of every dependency, as written and as its `package`: `x-rust-type` refers to a crate by
    /// package.
    pub(crate) fn dependency_names(&self) -> Vec<String> {
        let mut out = vec![];
        for d in &self.deps {
            for name in [&d.name, &d.package] {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
        out
    }

    /// Returns the dependency on Honig, by package so a renamed one counts too.
    pub(crate) fn runtime(&self) -> Option<&Dependency> {
        self.deps.iter().find(|d| d.package == RUNTIME)
    }

    /// Does the dependency `name` take its version from `[workspace.dependencies]` (`workspace = true`)?
    pub(crate) fn inherits(&self, name: &str) -> bool {
        let entry = self.doc.get("dependencies").and_then(|d| d.get(name));
        entry.and_then(|e| e.get("workspace")).and_then(Item::as_bool) == Some(true)
    }

    /// Does the crate depend on `name`?
    pub(crate) fn has_dependency(&self, name: &str) -> bool {
        self.dependency(name).is_some()
    }
}

/// Returns the strings of a TOML array. `None` when `item` is absent, not an array or contains anything but strings.
pub(super) fn string_array(item: Option<&Item>) -> Option<Vec<String>> {
    item?.as_array()?.iter().map(|v| v.as_str().map(str::to_owned)).collect()
}
