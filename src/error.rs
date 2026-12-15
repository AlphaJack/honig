//! What can go wrong besides the description itself: files, the `Cargo.toml` of the user, remote references and the
//! generated code. Problems in a description are [`crate::diag::Diagnostic`]s instead.

use std::fmt;
use std::path::PathBuf;

/// A failure outside the description.
#[derive(Debug)]
pub enum Error {
    /// A file could not be opened or written.
    Io {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// The manifest is not valid TOML.
    Toml(toml_edit::TomlError),
    /// `cargo metadata` failed on the manifest.
    Metadata {
        /// The manifest.
        path: PathBuf,
        /// What cargo said.
        message: String,
    },
    /// A manifest entry that must be a table or a list is not.
    Shape {
        /// The entry such as `[features]`.
        entry: String,
        /// What it must be.
        kind: &'static str,
    },
    /// The manifest has no `[package.metadata.honig]`.
    NoTable(PathBuf),
    /// A table of settings has a key that is no setting: a typo is not ignored.
    UnknownSetting {
        /// The table: `[package.metadata.<name>]` or one of its modules.
        table: String,
        /// The key.
        key: String,
        /// Every setting there is.
        known: Vec<&'static str>,
    },
    /// The modules: a setting outside a module, a name that is no module, two modules on one output.
    Module {
        /// The table: `[package.metadata.<name>]` or one of its modules.
        table: String,
        /// What is wrong and how to fix it.
        message: String,
    },
    /// the `honig` dependency requires another version than the generator's. It says how to fix it.
    Runtime(String),
    /// A dependency or a feature that generated code needs is missing. It says the `cargo add` lines that fix it.
    Dependencies(String),
    /// A setting has the wrong kind of value.
    Setting {
        /// The table: `[package.metadata.<name>]` or its `derives`.
        table: String,
        /// The setting.
        key: String,
        /// What it must contain.
        expected: String,
        /// What it contains.
        found: String,
    },
    /// A remote reference could not be fetched.
    Fetch {
        /// The reference.
        url: String,
        /// Why.
        message: String,
    },
    /// A reference with a scheme other than a path, `http` or `https`.
    Scheme(String),
    /// Generated tokens that do not form a Rust file: a bug in the generator.
    Unparsable {
        /// The generated file.
        file: String,
        /// Why.
        source: syn::Error,
    },
    /// A fixture description of this repository does not generate.
    Fixture {
        /// The description.
        spec: PathBuf,
        /// Its diagnostics.
        diagnostics: crate::diag::Diagnostics,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Toml(e) => write!(f, "Cargo.toml: {e}"),
            Self::Metadata { path, message } => write!(f, "{}: cargo metadata: {message}", path.display()),
            Self::Shape { entry, kind } => write!(f, "Cargo.toml: {entry} is not a {kind}"),
            Self::NoTable(path) => {
                write!(
                    f,
                    "{} has no [package.metadata.honig] table. Add one, or run `cargo honig init <spec>`.",
                    path.display()
                )
            }
            Self::Setting { table, key, expected, found } => {
                write!(f, "[{table}] `{key}` must be {expected}, found {found}")
            }
            Self::UnknownSetting { table, key, known } => {
                write!(f, "[{table}] has no setting `{key}`. The settings are {}", known.join(", "))
            }
            Self::Module { table, message } => write!(f, "[{table}] {message}"),
            Self::Runtime(message) => write!(f, "Cargo.toml: the honig dependency {message}"),
            Self::Dependencies(lines) => write!(f, "Cargo.toml: {}", dependencies_message(lines)),
            Self::Fetch { url, message } => write!(f, "{url}: {message}"),
            Self::Scheme(uri) => write!(f, "unsupported URI scheme in `{uri}`"),
            Self::Unparsable { file, source } => write!(f, "{file}: generated code does not parse: {source}"),
            Self::Fixture { spec, diagnostics } => {
                write!(f, "{}: does not generate:", spec.display())?;
                diagnostics.0.iter().try_for_each(|d| write!(f, "\n{d}"))
            }
        }
    }
}

/// What [`Error::Dependencies`] says, with its `cargo add` `lines`.
pub(crate) fn dependencies_message(lines: &str) -> String {
    format!("generated code needs these dependencies. Run:\n\n{lines}")
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Toml(e) => Some(e),
            Self::Unparsable { source, .. } => Some(source),
            Self::Metadata { .. }
            | Self::Shape { .. }
            | Self::NoTable(_)
            | Self::Setting { .. }
            | Self::UnknownSetting { .. }
            | Self::Module { .. }
            | Self::Runtime(_)
            | Self::Dependencies(_)
            | Self::Fetch { .. }
            | Self::Scheme(_)
            | Self::Fixture { .. } => None,
        }
    }
}

impl From<toml_edit::TomlError> for Error {
    fn from(e: toml_edit::TomlError) -> Self {
        Self::Toml(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error that wraps another gives it as its source.
    #[test]
    fn an_io_error_is_the_source() {
        let source = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
        let e = Error::Io { path: "orders.yaml".into(), source };
        assert_eq!(std::error::Error::source(&e).map(ToString::to_string).as_deref(), Some("no such file"));
    }
}
