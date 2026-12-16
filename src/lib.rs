#![doc = env!("CARGO_PKG_DESCRIPTION")]
//!
//! 2.0, 3.0 and 3.1 descriptions are upgraded to 3.2 first.
//!
//! [`run`] is `cargo honig` as a function. The command line is the interface: this crate has no other public API.
//!
//! ```no_run
//! let code = cargo_honig::run(["generate".to_owned()]);
//! # drop(code);
//! ```
//!
//! The pipeline in order: load, bundle refs, upgrade to 3.2, typed model, validate, IR and emit.

mod asyncapi;
mod cli;
mod diag;
mod disk;
mod emit;
mod error;
mod fixtures;
mod generate;
mod in_place;
mod ir;
mod json;
mod lines;
mod load;
mod manifest;
mod merge;
mod messaging;
#[cfg(feature = "overlays")]
mod overlay;
mod parse;
mod requirement;
mod resolve;
mod schema_ids;
mod settings;
mod spec;
mod text;
mod upgrade;
mod validate;
mod version;
mod walk;
mod ws;

#[cfg(test)]
mod tests;

pub use cli::{run, usage};

/// What the benches and `tests/regen.rs` call. Not part of the API: any release may change it.
#[doc(hidden)]
pub mod __private {
    pub use crate::cli::generate_files;
    pub use crate::emit::Options;
    #[cfg(feature = "scaffold")]
    pub use crate::emit::rust::Scaffold;
    pub use crate::emit::rust::{Item, ItemKind, RUNTIME_VERSION};
    pub use crate::error::Error;
    pub use crate::fixtures::{e2e_files, fixtures};
    pub use crate::generate::{generate, generate_all};
    pub use crate::json::Pointer;
    pub use crate::lines::spans;
    /// The phases of [`generate_all`] one at a time: the scaling bench measures each alone.
    pub mod phases {
        pub use crate::generate::{Ir, Loaded, Trees, emit, ir, load, print};
    }
}
