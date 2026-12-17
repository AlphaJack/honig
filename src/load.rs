//! Loading a document from end to end: parse, bundle, upgrade, model and validate.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json::Pointer;
use crate::json::{Doc, Externals};
use crate::spec::OpenApi;
use crate::{resolve, spec, upgrade, validate};

/// Result of loading a document: the model if it parsed and every diagnostic.
#[derive(Debug)]
pub(crate) struct Loaded {
    /// The bundled document as a 3.2 JSON value.
    pub value: Option<Value>,
    /// The typed model if the document parsed.
    pub model: Option<OpenApi>,
    /// Every problem found in order.
    pub diagnostics: Diagnostics,
    /// The text of each `externalValue` loaded with the document.
    pub externals: Externals,
    /// The version that the document was written in before its upgrade to 3.2.
    pub source: Option<crate::version::Version>,
    /// The WebSocket channels of the AsyncAPI documents.
    pub messaging: crate::asyncapi::Messaging,
}

impl Loaded {
    fn failed(diagnostics: Diagnostics) -> Self {
        Self {
            value: None,
            model: None,
            diagnostics,
            externals: Externals::new(),
            source: None,
            messaging: crate::asyncapi::Messaging::default(),
        }
    }

    /// Returns a ref-resolving view of the document.
    pub(crate) fn doc(&self) -> Option<Doc> {
        self.value.clone().map(|v| {
            let mut doc = Doc::new(v);
            doc.externals.clone_from(&self.externals);
            doc
        })
    }
}

/// Loads a document from text. External refs resolve against the working directory.
#[cfg(test)]
pub(crate) fn load_str(text: &str) -> Loaded {
    let mut diagnostics = Diagnostics::default();
    match crate::parse::parse_str(text) {
        Ok((v, _)) => process(v, resolve::Base::new(None), diagnostics),
        Err(e) => {
            diagnostics.push(crate::diag::Diagnostic::error(Pointer::root(), e.message));
            Loaded::failed(diagnostics)
        }
    }
}

/// Loads a document from a file. External refs resolve against its directory;
/// `http(s)://` refs are fetched when the generator is built with `remote-refs`.
#[cfg(test)]
pub(crate) fn load_path(path: &Path) -> Loaded {
    load_path_with(path, resolve::Base::new(path.parent()), &[])
}

/// Loads a document from a file and resolves its refs from `base`. Tests pass `Base::offline` to check a document without the
/// network. `overlays` apply in order to the document as written before its external refs are bundled.
pub(crate) fn load_path_with(path: &Path, base: resolve::Base<'_>, overlays: &[PathBuf]) -> Loaded {
    let mut diagnostics = Diagnostics::default();
    match base.load(path) {
        Ok((mut v, _)) => {
            let mut messaging = crate::asyncapi::Messaging::default();
            if crate::asyncapi::read::is_asyncapi(&v) {
                let inlined = resolve::inline_externals(v, base, &[path.to_path_buf()], &mut diagnostics);
                match crate::asyncapi::read(&inlined, &mut diagnostics) {
                    Some((openapi, read)) => (v, messaging) = (openapi, read),
                    None => return Loaded::failed(diagnostics),
                }
            }
            for file in overlays {
                match base.load(file) {
                    Ok((o, _)) => apply_overlay(&mut v, &o, file, &mut diagnostics),
                    Err(d) => diagnostics.push(d),
                }
            }
            Loaded { messaging, ..process(v, base, diagnostics) }
        }
        Err(d) => {
            diagnostics.push(d);
            Loaded::failed(diagnostics)
        }
    }
}

/// Loads several root documents as one ([`crate::merge`]), each file read with `read`. One file loads as
/// [`load_path_with`] does. `overlays` apply to the merged document.
pub(crate) fn load_paths_with(paths: &[PathBuf], overlays: &[PathBuf], read: resolve::Read<'_>) -> Loaded {
    let mut loaded = merged(paths, overlays, read);
    let files: Vec<&PathBuf> = paths.iter().chain(overlays).collect();
    loaded.messaging.locate(&mut loaded.diagnostics);
    place(&mut loaded.diagnostics, &files, paths.len() == 1, read);
    loaded
}

/// Gives each diagnostic without a place the line of its pointer in its file, one of `files`: the file that the
/// pointer starts with before `#`, else the first when `single` (one description).
fn place(diagnostics: &mut Diagnostics, files: &[&PathBuf], single: bool, read: resolve::Read<'_>) {
    for (i, file) in files.iter().enumerate() {
        let own = |d: &crate::diag::Diagnostic| {
            d.place.is_none()
                && match &d.file {
                    Some(name) => Path::new(&**name) == file.as_path(),
                    None => single && i == 0,
                }
        };
        let pointers: Vec<&Pointer> = diagnostics.iter().filter(|d| own(d)).map(|d| &d.pointer).collect();
        if pointers.is_empty() {
            continue;
        }
        let Ok(text) = read(file) else { continue };
        let mut lines = crate::lines::lines(&text, &pointers).into_iter();
        for d in diagnostics.0.iter_mut().filter(|d| own(d)) {
            let line = lines.next().flatten();
            d.place = line.map(|line| crate::diag::Place { file: file.display().to_string(), line, column: None });
        }
    }
}

/// Loads `paths` as [`load_paths_with`] does, before the diagnostics get their places.
fn merged(paths: &[PathBuf], overlays: &[PathBuf], read: resolve::Read<'_>) -> Loaded {
    if let [path] = paths {
        return load_path_with(path, resolve::Base::new(path.parent()).reading(read), overlays);
    }
    let mut diagnostics = Diagnostics::default();
    let Some((mut v, messaging, socket_files)) = crate::merge::merge(paths, read, &mut diagnostics) else {
        return Loaded::failed(diagnostics);
    };
    if diagnostics.has_errors() {
        return Loaded::failed(diagnostics);
    }
    let base = resolve::Base::new(paths.first().and_then(|p| p.parent())).reading(read);
    for file in overlays {
        match base.load(file) {
            Ok((o, _)) => apply_overlay(&mut v, &o, file, &mut diagnostics),
            Err(d) => diagnostics.push(d),
        }
    }
    crate::merge::addresses_clash(&v, &messaging, &socket_files, &mut diagnostics);
    Loaded { messaging, ..process(v, base, diagnostics) }
}

/// Applies the overlay `o`, loaded from `file`, to `doc`.
#[cfg(feature = "overlays")]
fn apply_overlay(doc: &mut Value, o: &Value, file: &Path, diags: &mut Diagnostics) {
    crate::overlay::apply(doc, o, &file.display().to_string(), diags);
}

/// Reports that this build cannot apply the overlay in `file`.
#[cfg(not(feature = "overlays"))]
fn apply_overlay(_: &mut Value, _: &Value, file: &Path, diags: &mut Diagnostics) {
    diags.push(crate::diag::Diagnostic::error(
        Pointer::root(),
        format!(
            "{}: this build cannot apply overlays: it was installed without the default `overlays` feature",
            file.display()
        ),
    ));
}

/// Validates a document as written. This uses its own `OpenAPI` version and
/// pointers into it. It does not report what an upgrade would translate.
///
/// Swagger 2.0 documents are checked against the 2.0 rules (`validate::v20`).
pub(crate) fn validate_path(path: &Path, read: resolve::Read<'_>) -> Diagnostics {
    let mut diagnostics = validated(path, read);
    place(&mut diagnostics, &[&path.to_path_buf()], true, read);
    diagnostics
}

/// Returns the problems of the description at `path` as [`validate_path`] does, before they get their places.
fn validated(path: &Path, read: resolve::Read<'_>) -> Diagnostics {
    let mut diagnostics = Diagnostics::default();
    let base = resolve::Base::new(path.parent()).reading(read);
    let original = match base.load(path) {
        Ok((v, _)) => v,
        Err(d) => {
            diagnostics.push(d);
            return diagnostics;
        }
    };
    let Some(version) = upgrade::detect(&original, &mut diagnostics) else { return diagnostics };
    if version == crate::version::Version::V20 {
        validate::v20::validate(&original, &mut diagnostics);
        return diagnostics;
    }
    let bundled = resolve::bundle_with(original, base, &mut diagnostics);
    validate::newer_fields(&bundled, version, &mut diagnostics);
    // Upgrading is internal here: only its errors are problems of the document.
    let mut upgrade_notes = Diagnostics::default();
    let Some(mut value) = upgrade::to_v32(bundled, &mut upgrade_notes) else {
        diagnostics.extend(upgrade_notes);
        return diagnostics;
    };
    for d in upgrade_notes.iter().filter(|d| d.level == crate::diag::Level::Error) {
        diagnostics.push(d.clone());
    }
    crate::in_place::cut(&mut value, &mut diagnostics);
    match spec::from_value(value.clone()) {
        Ok(model) => validate::v32::validate_as(&model, &Doc::new(value), version, &mut diagnostics),
        Err(d) => push_decode_error(&mut diagnostics, d),
    }
    diagnostics
}

/// Records the error that stopped the decoding of the model, unless an earlier step reported an error at its place.
fn push_decode_error(diagnostics: &mut Diagnostics, d: crate::diag::Diagnostic) {
    let level = crate::diag::Level::Error;
    if !diagnostics.iter().any(|e| e.level == level && e.pointer == d.pointer) {
        diagnostics.push(d);
    }
}

fn process(value: Value, base: resolve::Base<'_>, mut diagnostics: Diagnostics) -> Loaded {
    let value = resolve::bundle_with(value, base, &mut diagnostics);
    let externals = resolve::read_externals(&value, base);
    // The upgrade reports what is wrong with the version: this only remembers it.
    let source = upgrade::detect(&value, &mut Diagnostics::default());
    if let Some(version) = source {
        validate::newer_fields(&value, version, &mut diagnostics);
    }
    let Some(mut value) = upgrade::to_v32(value, &mut diagnostics) else {
        return Loaded::failed(diagnostics);
    };
    crate::in_place::cut(&mut value, &mut diagnostics);
    let model = match spec::from_value(value.clone()) {
        Ok(m) => m,
        Err(d) => {
            push_decode_error(&mut diagnostics, d);
            let messaging = crate::asyncapi::Messaging::default();
            return Loaded { value: Some(value), model: None, diagnostics, externals, source, messaging };
        }
    };
    let doc = Doc::new(value.clone());
    let version = source.unwrap_or(crate::version::Version::V32);
    validate::v32::validate_as(&model, &doc, version, &mut diagnostics);
    let messaging = crate::asyncapi::Messaging::default();
    Loaded { value: Some(value), model: Some(model), diagnostics, externals, source, messaging }
}
