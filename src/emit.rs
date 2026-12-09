//! Code emission: the IR to source files with one module per target language.

pub(crate) mod rust;

use crate::settings::{ClientSettings, ServerSettings};

/// What to generate whatever the language. Start from [`Options::default`] and set the fields you need.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Options {
    /// The client and its settings: `None` emits no client.
    pub client: Option<ClientSettings>,
    /// The server and its settings: `None` emits no server.
    pub server: Option<ServerSettings>,
    /// Emit tests that decode the description's examples into the generated types.
    pub tests: bool,
    /// Objects without `additionalProperties` keep unknown keys in `extra`.
    pub keep_unknown: bool,
    /// The only operations that the client calls and the server serves, by `operationId` (or their generated name).
    /// `None` means every one. The module contains only those and the types that they reach.
    pub operations: Option<Vec<String>>,
    /// Overlay files applied in order to the description before it is parsed.
    pub overlays: Vec<std::path::PathBuf>,
    /// What only Rust output needs: set from the crate's `Cargo.toml` by the command line.
    pub(crate) rust: rust::Options,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            client: Some(ClientSettings::default()),
            server: Some(ServerSettings::default()),
            tests: false,
            keep_unknown: false,
            operations: None,
            overlays: vec![],
            rust: rust::Options::default(),
        }
    }
}
