//! `$ref` bundling: external file refs (`other.yaml#/X`) are pulled into the root document. So every later pass only
//! sees local refs, which [`Doc`](crate::json::Doc) resolves. Schemas become `#/components/schemas/<name>` (2.0:
//! `#/definitions/<name>`). Everything else is inlined.
//!
//! Remote (`http(s)`) refs are fetched only when the generator is built with `remote-refs` for `x86_64` or `aarch64`.
//! Otherwise they are reported.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::diag::Diagnostics;
use crate::error::Error;
use crate::json::{Fields, Keyword, Member, Pointer, escape_token, is_data, join, pointer};
use crate::walk::{self, Obj, Visit};

/// Can the generator fetch `http(s)` refs: built with `remote-refs` for `x86_64` or `aarch64`?
pub(crate) const REMOTE_REFS: bool = imp::REMOTE_REFS;

#[cfg(not(all(feature = "remote-refs", any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod offline;
#[cfg(all(feature = "remote-refs", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod remote;
pub(crate) mod security;

#[cfg(not(all(feature = "remote-refs", any(target_arch = "x86_64", target_arch = "aarch64"))))]
use offline as imp;
#[cfg(all(feature = "remote-refs", any(target_arch = "x86_64", target_arch = "aarch64")))]
use remote as imp;

use imp::download;

/// Returns the text of the file at a path: from disk, or from files that the caller keeps in memory.
pub(crate) type Read<'a> = &'a dyn Fn(&Path) -> Result<String, Error>;

/// Where relative refs resolve, how files are read and whether `http(s)` refs may be fetched.
#[derive(Clone, Copy)]
pub(crate) struct Base<'a> {
    /// Directory of the root file (`None` for documents loaded from a string).
    pub dir: Option<&'a Path>,
    /// Fetch `http(s)://` refs. [`Base::new`] sets it with `remote-refs`.
    pub remote: bool,
    /// Reads the root file, its overlays and its external refs. [`Base::new`] reads from disk.
    pub read: Read<'a>,
}

impl std::fmt::Debug for Base<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Base").field("dir", &self.dir).field("remote", &self.remote).finish_non_exhaustive()
    }
}

impl<'a> Base<'a> {
    /// Refs relative to `dir`; remote refs fetched when the feature is built in.
    pub(crate) const fn new(dir: Option<&'a Path>) -> Self {
        Self { dir, remote: REMOTE_REFS, read: &crate::disk::read }
    }

    /// Returns `self` reading files with `read`.
    pub(crate) const fn reading(self, read: Read<'a>) -> Self {
        Self { read, ..self }
    }

    /// Parses the YAML or JSON file at `path`, read with [`Base::read`].
    pub(crate) fn load(self, path: &Path) -> Result<(Value, crate::parse::Format), crate::diag::Diagnostic> {
        let text = (self.read)(path)
            .map_err(|e| crate::diag::Diagnostic::error(Pointer::root(), format!("cannot open {e}")))?;
        crate::parse::parse_str(&text).map_err(|e| e.in_file(path))
    }

    /// Refs relative to `dir`. `http(s)` refs are reported and never fetched whatever the build.
    #[cfg(test)]
    pub(crate) const fn offline(dir: Option<&'a Path>) -> Self {
        Self { dir, remote: false, read: &crate::disk::read }
    }
}

impl Base<'_> {
    fn path(self, file: &str) -> PathBuf {
        if is_http(file) { PathBuf::from(file) } else { self.dir.unwrap_or_else(|| Path::new(".")).join(file) }
    }

    /// Returns a ref to bundle. That is a relative file or a URL when remote refs are on.
    fn is_external(self, r: &str) -> bool {
        is_relative(r) || (self.remote && is_http(r))
    }
}

/// Rounds of adopting component files: a handful reaches a fixpoint for any realistic nesting.
const MAX_ADOPTION_PASSES: usize = 16;

/// Bundles the external file refs of `root` into it. `base` says where they resolve from.
pub(crate) fn bundle_with(mut root: Value, base: Base<'_>, diags: &mut Diagnostics) -> Value {
    crate::schema_ids::rebase(&mut root, diags);
    let mut cache: BTreeMap<PathBuf, Value> = BTreeMap::new();
    security_scheme_uris(&mut root, base, &mut cache, diags);
    let mut names: BTreeMap<String, String> = BTreeMap::new(); // canonical "file#frag" to component name
    let mut hoisted_names: BTreeMap<String, (&'static str, String)> = BTreeMap::new();
    let layout = Layout::of(&root);
    // A handful of passes reaches a fixpoint for any realistic nesting depth.
    for _ in 0..MAX_ADOPTION_PASSES {
        let adopted = adopt_component_files(&mut root, layout, base, &mut cache, &mut names, &mut hoisted_names, diags);
        let mut b =
            Bundler { layout, base, cache: &mut cache, names: &mut names, diags, new_schemas: vec![], changed: false };
        walk::walk(&mut root, &mut b);
        let new_schemas = std::mem::take(&mut b.new_schemas);
        let mut changed = b.changed || adopted;
        let existing: Vec<(String, String)> = ["parameters", "requestBodies", "responses", "headers"]
            .iter()
            .flat_map(|k| {
                (layout.section(k).and_then(|s| root.pointer(s.as_str())).and_then(Value::as_object).into_iter())
                    .flat_map(|m| m.keys().map(|n| ((*k).to_owned(), n.clone())))
            })
            .collect();
        let mut hoist =
            Hoist { layout, base, cache: b.cache, diags: b.diags, names: &mut hoisted_names, existing, new: vec![] };
        changed |= hoist.run(&mut root, "", "", &Pointer::root());
        let hoisted = std::mem::take(&mut hoist.new);
        for (kind, name, value) in hoisted {
            if let Some(map) = layout.section_mut(&mut root, kind) {
                map.insert(name, value);
                changed = true;
            }
        }
        if !new_schemas.is_empty()
            && let Some(schemas) = layout.section_mut(&mut root, "schemas")
        {
            schemas.extend(new_schemas);
            changed = true;
        }
        if !changed {
            break;
        }
    }
    security_scheme_uris(&mut root, base, &mut cache, diags);
    root
}

/// Renames 3.2 Security Requirement keys that are URIs of Security Scheme Objects
/// instead of component names. Each one becomes a component name. Local
/// URIs become the component that they point at. External ones become a copy added to
/// `components.securitySchemes`. A component name wins over a URI (3.2
/// "Security Considerations"). Keys that resolve nowhere are left alone for
/// validation to report.
fn security_scheme_uris(
    root: &mut Value,
    base: Base<'_>,
    cache: &mut BTreeMap<PathBuf, Value>,
    diags: &mut Diagnostics,
) {
    // Swagger 2.0 (`securityDefinitions`) has names only and never URIs.
    if root.has(Member::Swagger) {
        return;
    }
    let self_uri = root.keyword(Member::SelfUri).and_then(Value::as_str).map(|s| s.trim_end_matches('#').to_owned());
    let doc = crate::json::Doc::new(std::mem::take(root));
    let keys = security::security_keys(&doc);
    *root = doc.root;
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for (ptr, key) in keys {
        let known =
            |root: &Value, n: &str| root.pointer("/components/securitySchemes").and_then(|m| m.get(n)).is_some();
        // A name with no fragment is a (missing) component name and not a file.
        // A Security Scheme URI must point into a document.
        if known(root, &key) || !key.contains('#') {
            continue;
        }
        let name = if let Some(n) = renamed.get(&key) {
            Some(n.clone())
        } else {
            let (file, frag) = key.split_once('#').unwrap_or((&key, ""));
            let local = file.is_empty() || self_uri.as_deref() == Some(file);
            let prefix = "/components/securitySchemes/";
            let name = if local {
                let frag = crate::json::percent_decode(frag);
                frag.strip_prefix(prefix)
                    .filter(|n| !n.contains('/'))
                    .map(crate::json::unescape_token)
                    .filter(|n| known(root, n))
            } else if base.is_external(&key) {
                // A document that refers to a scheme in another document that it does not
                // ship is still valid (OAI 3.2 suite). It is a warning here and a
                // refusal when generating a server.
                let mut fetch_diags = Diagnostics::default();
                let scheme = fetch(&key, base, cache, &mut fetch_diags, &ptr);
                for d in fetch_diags.iter() {
                    diags.warning(d.pointer.clone(), d.message.clone());
                }
                scheme.map(|scheme| {
                    let stem = frag.rsplit('/').find(|t| !t.is_empty()).map_or_else(
                        || "external".to_owned(),
                        |t| crate::json::unescape_token(&crate::json::percent_decode(t)),
                    );
                    let mut name = stem.clone();
                    let mut i = 2;
                    while known(root, &name) {
                        name = format!("{stem}{i}");
                        i += 1;
                    }
                    if let Some(map) = components_mut(root, "securitySchemes") {
                        map.insert(name.clone(), scheme);
                    }
                    name
                })
            } else {
                None
            };
            if let Some(n) = &name {
                renamed.insert(key.clone(), n.clone());
            }
            name
        };
        let Some(name) = name else { continue };
        if let Some(Value::Object(req)) = root.pointer_mut(ptr.as_str()) {
            // Renaming would replace the scopes of the entry that already has this name. Same scopes lose nothing.
            // Different ones are an error, which refuses generation: the key goes, so nothing else reports it.
            let same = req.get(&name).is_some_and(|own| req.get(&key) == Some(own));
            let scopes = req.shift_remove(&key);
            if req.contains_key(&name) && !same {
                diags.error(ptr, format!("`{key}` and `{name}` are one scheme with different scopes"));
            } else if let Some(scopes) = scopes {
                req.insert(name, scopes);
            }
        }
    }
}

/// Returns a ref to another local file (not a fragment and not a URL).
fn is_relative(r: &str) -> bool {
    !r.starts_with('#') && !r.contains("://")
}

fn is_http(r: &str) -> bool {
    r.starts_with("https://") || r.starts_with("http://")
}

/// Returns the text of every `externalValue` in `root`, read with `base`, or why it could not be read. The IR
/// checks examples against it without touching files.
pub(crate) fn read_externals(root: &Value, base: Base<'_>) -> crate::json::Externals {
    let mut uris = BTreeSet::new();
    external_values(root, &mut uris);
    uris.into_iter().map(|uri| (uri.clone(), read_external(base, &uri).map_err(|e| e.to_string()))).collect()
}

fn external_values(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(o) => {
            if let Some(Value::String(uri)) = o.keyword(Member::ExternalValue) {
                out.insert(uri.clone());
            }
            o.values().for_each(|v| external_values(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| external_values(v, out)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Returns the text of an `externalValue`. That is a file relative to the directory of `base`, read with its `read`,
/// or a URL when the generator is built with `remote-refs`.
///
/// # Errors
/// The file cannot be opened or the URL fetched.
fn read_external(base: Base<'_>, uri: &str) -> Result<String, Error> {
    if is_http(uri) {
        return download(uri);
    }
    if uri.contains("://") {
        return Err(Error::Scheme(uri.to_owned()));
    }
    let path = base.path(&crate::json::percent_decode(uri));
    (base.read)(&path)
}

/// Resolves `rel` against the document at `file` (a path or a URL),
/// collapsing `.` and `..` segments.
fn join_ref(file: &str, rel: &str) -> String {
    if !is_http(file) {
        // A ref is a URI reference: its separator is `/` on every OS.
        return file.rsplit_once('/').map_or_else(|| rel.to_owned(), |(dir, _)| format!("{dir}/{rel}"));
    }
    let scheme_end = file.find("://").map(|i| i + "://".len()).unwrap_or_default();
    let host_end = file.get(scheme_end..).and_then(|t| t.find('/')).map_or(file.len(), |i| scheme_end + i);
    let origin = file.get(..host_end).unwrap_or(file);
    let path = file.get(host_end..).unwrap_or("");
    let mut segs: Vec<&str> = if rel.starts_with('/') {
        vec![]
    } else {
        let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or_default();
        dir.split('/').filter(|x| !x.is_empty()).collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            other => segs.push(other),
        }
    }
    format!("{origin}/{}", segs.join("/"))
}

fn load(
    path: &Path,
    base: Base<'_>,
    cache: &mut BTreeMap<PathBuf, Value>,
    diags: &mut Diagnostics,
    at: &Pointer,
) -> Option<Value> {
    if let Some(v) = cache.get(path) {
        return Some(v.clone());
    }
    let url = path.to_string_lossy();
    if is_http(&url) {
        let parsed = download(&url)
            .map_err(|e| e.to_string())
            .and_then(|t| crate::parse::parse_str(&t).map(|(v, _)| v).map_err(|d| d.message));
        return match parsed {
            Ok(mut v) => {
                crate::schema_ids::rebase_fetched(&mut v, &url);
                cache.insert(path.to_path_buf(), v.clone());
                Some(v)
            }
            Err(e) => {
                diags.error(at, format!("cannot fetch remote reference `{url}`: {e}"));
                None
            }
        };
    }
    match base.load(path) {
        Ok((mut v, _)) => {
            crate::schema_ids::rebase_fetched(
                &mut v,
                &format!("file://{}", crate::disk::canonical(path.to_path_buf()).display()),
            );
            cache.insert(path.to_path_buf(), v.clone());
            Some(v)
        }
        Err(d) => {
            diags.error(at, format!("cannot load external reference: {}", d.message));
            None
        }
    }
}

/// Rewrites relative refs inside a value copied from `file` so they stay
/// correct once the value lives in the root document.
fn rebase(v: &mut Value, file: &str) {
    crate::json::each_object_mut(v, &Pointer::root(), "", &mut |o, _| {
        // `$dynamicRef` too: in a fetched document it refers to that document as `$ref` does.
        for key in ["$ref", "$dynamicRef"] {
            if let Some(Value::String(r)) = o.get_mut(key) {
                if let Some(frag) = r.strip_prefix('#') {
                    *r = format!("{file}#{frag}");
                } else if is_relative(r) {
                    *r = join_ref(file, r);
                }
            }
        }
    });
}

fn fetch(
    r: &str,
    base: Base<'_>,
    cache: &mut BTreeMap<PathBuf, Value>,
    diags: &mut Diagnostics,
    at: &Pointer,
) -> Option<Value> {
    let (file, frag) = r.split_once('#').unwrap_or((r, ""));
    let path = base.path(file);
    let doc = load(&path, base, cache, diags, at)?;
    // A fragment that is no pointer refers to an `$anchor` of the document.
    let anchored =
        (!frag.is_empty() && !frag.starts_with('/')).then(|| crate::schema_ids::anchor(&doc, frag)).flatten();
    let Some(target) = pointer(&doc, &anchored.unwrap_or_else(|| Pointer::from_escaped(frag))) else {
        diags.error(at, format!("`{r}` does not resolve"));
        return None;
    };
    let mut target = target.clone();
    rebase(&mut target, file);
    Some(target)
}

struct Bundler<'a> {
    layout: Layout,
    base: Base<'a>,
    cache: &'a mut BTreeMap<PathBuf, Value>,
    names: &'a mut BTreeMap<String, String>,
    diags: &'a mut Diagnostics,
    new_schemas: Vec<(String, Value)>,
    changed: bool,
}

impl Visit for Bundler<'_> {
    fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
        // An external `$dynamicRef` is bundled like a `$ref`: its target becomes a component and keeps its
        // `$dynamicAnchor`, so the reference stays bookended.
        let keyword = if s.has(Keyword::Ref) { Keyword::Ref } else { Keyword::DynamicRef }.as_str();
        let Some(r) = s.get(keyword).and_then(Value::as_str).map(String::from) else { return };
        if r.contains("://") && !self.base.is_external(&r) {
            let message = if is_http(&r) {
                format!(
                    "remote reference `{r}` needs honig built with its default `remote-refs` feature for `x86_64` \
                     or `aarch64` (cargo install {})",
                    env!("CARGO_PKG_NAME")
                )
            } else {
                format!("the scheme of `{r}` is not supported: a remote reference is fetched over http or https")
            };
            self.diags.error(ptr, message);
            s.remove(keyword);
            self.changed = true;
            return;
        }
        if !self.base.is_external(&r) {
            return;
        }
        let key = canonical_key(&r, self.base);
        let name = match self.names.get(&key) {
            Some(n) => n.clone(),
            None => {
                let Some(target) = fetch(&r, self.base, self.cache, self.diags, ptr) else {
                    s.remove(keyword);
                    return;
                };
                let stem = r
                    .rsplit(['/', '#'])
                    .find(|t| !t.is_empty())
                    .map_or("External", |t| {
                        t.trim_end_matches(".yaml").trim_end_matches(".yml").trim_end_matches(".json")
                    })
                    .to_owned();
                let mut name = stem.clone();
                let mut i = 2;
                while self.names.values().any(|n| n == &name) {
                    name = format!("{stem}{i}");
                    i += 1;
                }
                self.names.insert(key, name.clone());
                self.new_schemas.push((name.clone(), target));
                name
            }
        };
        s.insert(keyword.into(), json!(self.layout.reference("schemas", &name)));
        self.changed = true;
    }
}

/// Inlines the external refs of an AsyncAPI document `root`: each `$ref` to another file or a URL is replaced by its
/// target, whose own refs resolve against its file. AsyncAPI keeps payload schemas inside messages, so only a schema
/// that refers back to itself across files gets a name: it moves to `components/schemas` and each of its refs points
/// there.
pub(crate) fn inline_externals(mut root: Value, base: Base<'_>, merged: &[PathBuf], diags: &mut Diagnostics) -> Value {
    let taken = root.pointer("/components/schemas").and_then(Value::as_object).into_iter().flatten();
    let taken = taken.map(|(k, _)| k.clone()).collect();
    let merged = merged.iter().map(|p| crate::disk::canonical(p.clone())).collect();
    let mut inliner =
        Inliner { base, cache: BTreeMap::new(), diags, merged, named: BTreeMap::new(), taken, stack: vec![] };
    inliner.inline(&mut root, &Pointer::root());
    let mut done = BTreeSet::new();
    while let Some((key, name)) =
        inliner.named.iter().find(|(k, _)| !done.contains(*k)).map(|(k, n)| (k.clone(), n.clone()))
    {
        done.insert(key.clone());
        let at = join(&Pointer::from_escaped("/components/schemas"), &name);
        let Some(mut target) = fetch(&key, base, &mut inliner.cache, inliner.diags, &at) else { continue };
        inliner.stack.push(key);
        inliner.inline(&mut target, &at);
        inliner.stack.pop();
        if let Some(schemas) = components_mut(&mut root, "schemas") {
            schemas.insert(name, target);
        }
    }
    root
}

/// The state of [`inline_externals`].
struct Inliner<'a, 'd> {
    base: Base<'a>,
    cache: BTreeMap<PathBuf, Value>,
    diags: &'d mut Diagnostics,
    /// The files merged into the same document: a ref to a schema of one stays a ref to it.
    merged: Vec<PathBuf>,
    /// The name under `components/schemas` of each target that refers back to itself, by its canonical key.
    named: BTreeMap<String, String>,
    /// The names under `components/schemas` the document has.
    taken: BTreeSet<String>,
    /// The canonical keys of the targets being inlined, outermost first.
    stack: Vec<String>,
}

impl Inliner<'_, '_> {
    /// Inlines the external refs inside `v`, which is at `at`.
    fn inline(&mut self, v: &mut Value, at: &Pointer) {
        match v {
            Value::Object(o) => {
                let external = o
                    .keyword(Member::Ref)
                    .and_then(Value::as_str)
                    .filter(|r| self.base.is_external(r))
                    .map(str::to_owned);
                let Some(r) = external else {
                    for (k, child) in o.iter_mut().filter(|(k, _)| !k.starts_with("x-")) {
                        self.inline(child, &join(at, k));
                    }
                    return;
                };
                let key = canonical_key(&r, self.base);
                let (file, frag) = key.split_once('#').unwrap_or((&key, ""));
                if frag.starts_with("/components/schemas/")
                    && self.merged.iter().any(|m| m.as_path() == Path::new(file))
                {
                    o.insert("$ref".to_owned(), json!(format!("#{frag}")));
                    return;
                }
                let ref_at = join(at, Member::Ref.as_str());
                if self.stack.contains(&key) {
                    let name = self.name(&key);
                    o.insert("$ref".to_owned(), json!(format!("#/components/schemas/{}", escape_token(&name))));
                    return;
                }
                let Some(mut target) = fetch(&r, self.base, &mut self.cache, self.diags, &ref_at) else {
                    o.remove(Member::Ref.as_str());
                    return;
                };
                self.stack.push(key);
                self.inline(&mut target, at);
                self.stack.pop();
                o.remove(Member::Ref.as_str());
                if o.is_empty() {
                    *v = target;
                } else {
                    // A schema with keywords beside its `$ref`: both apply.
                    o.insert("allOf".to_owned(), json!([target]));
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter_mut().enumerate() {
                    self.inline(item, &join(at, &i.to_string()));
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    /// Returns the name under `components/schemas` of the target `key`, given once: the last part of its fragment, or
    /// its file's name, numbered when taken.
    fn name(&mut self, key: &str) -> String {
        if let Some(name) = self.named.get(key) {
            return name.clone();
        }
        let (file, frag) = key.split_once('#').unwrap_or((key, ""));
        let stem = Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let wanted = frag.rsplit('/').next().filter(|s| !s.is_empty()).map_or(stem, str::to_owned);
        let mut name = wanted.clone();
        let mut n = 1;
        while self.taken.contains(&name) || self.named.values().any(|v| *v == name) {
            n += 1;
            name = format!("{wanted}{n}");
        }
        self.named.insert(key.to_owned(), name.clone());
        name
    }
}

/// Returns the identity of an external target: canonical file path plus fragment. So
/// `../schemas/A.yml` and `./A.yml` that refer to the same file are one schema.
fn canonical_key(r: &str, base: Base<'_>) -> String {
    let (file, frag) = r.split_once('#').unwrap_or((r, ""));
    let path = base.path(file);
    let path = crate::disk::canonical(path);
    format!("{}#{frag}", path.display())
}

/// Component sections whose external entries are adopted as themselves.
const ADOPTED: [&str; 5] = ["schemas", "parameters", "requestBodies", "responses", "headers"];

/// Adopts `components.schemas.X: {$ref: other.yaml}`: the schema of the file becomes X itself (not a new component plus
/// an alias). The same goes for parameters, request bodies, responses and headers, and for a whole section given as one
/// file (`components.parameters: {$ref: parameters/_index.yml}`).
fn adopt_component_files(
    root: &mut Value,
    layout: Layout,
    base: Base<'_>,
    cache: &mut BTreeMap<PathBuf, Value>,
    names: &mut BTreeMap<String, String>,
    hoisted: &mut BTreeMap<String, (&'static str, String)>,
    diags: &mut Diagnostics,
) -> bool {
    let mut changed = false;
    for kind in ADOPTED {
        let Some(at) = layout.section(kind) else { continue };
        let Some(section) = root.pointer_mut(at.as_str()) else { continue };
        if let Some(r) = single_external_ref(section, base) {
            *section = fetch(&r, base, cache, diags, &at).unwrap_or_else(|| json!({}));
            changed = true;
        }
        let Some(entries) = section.as_object_mut() else { continue };
        for (name, entry) in entries.iter_mut() {
            let Some(r) = single_external_ref(entry, base) else { continue };
            let at = join(&at, name);
            if let Some(target) = fetch(&r, base, cache, diags, &at) {
                let key = canonical_key(&r, base);
                if kind == "schemas" {
                    names.insert(key, name.clone());
                } else {
                    hoisted.insert(key, (kind, name.clone()));
                }
                *entry = target;
                changed = true;
            }
        }
    }
    changed
}

/// Returns the target of `{ "$ref": "<external file>" }` with no sibling keys.
fn single_external_ref(v: &Value, base: Base<'_>) -> Option<String> {
    let o = v.as_object()?;
    (o.len() == 1).then_some(())?;
    o.keyword(Member::Ref).and_then(Value::as_str).filter(|r| base.is_external(r)).map(String::from)
}

/// Returns the component section for an external ref found at `key` inside `container`,
/// or `None` to inline it.
fn component_kind(container: &str, key: &str) -> Option<&'static str> {
    match (container, key) {
        ("parameters", _) => Some("parameters"),
        (_, "requestBody") => Some("requestBodies"),
        ("responses", _) => Some("responses"),
        ("headers", _) => Some("headers"),
        _ => None,
    }
}

/// Every remaining external ref (non-schema contexts). Parameters, request
/// bodies, responses and headers become components once per target. So
/// operations that share a file share its types. Anything else is inlined.
struct Hoist<'a> {
    layout: Layout,
    base: Base<'a>,
    cache: &'a mut BTreeMap<PathBuf, Value>,
    diags: &'a mut Diagnostics,
    /// canonical "file#frag" to (component section, name) across passes.
    names: &'a mut BTreeMap<String, (&'static str, String)>,
    /// (section, name) of components already in the document.
    existing: Vec<(String, String)>,
    new: Vec<(&'static str, String, Value)>,
}

impl Hoist<'_> {
    /// Hoists the external refs inside `v`, at `ptr`. The value of an `x-` extension is opaque: a `$ref` inside it is no
    /// Reference Object, so it is not loaded.
    fn run(&mut self, v: &mut Value, container: &str, key: &str, ptr: &Pointer) -> bool {
        let mut changed = false;
        match v {
            Value::Object(o) => {
                if let Some(r) = self.external_ref(o) {
                    // A kind the version has no section for (2.0 headers) is inlined.
                    let kind = component_kind(container, key).filter(|k| self.layout.section(k).is_some());
                    *v = match kind {
                        Some(kind) => self.component(&r, kind, ptr).map_or_else(
                            || json!({}),
                            |name| json!({ Member::Ref.as_str(): self.layout.reference(kind, &name) }),
                        ),
                        None => fetch(&r, self.base, self.cache, self.diags, ptr).unwrap_or_else(|| json!({})),
                    };
                    return true;
                }
                for (k, c) in o.iter_mut() {
                    // A map of Example Objects, each of which may be a Reference Object. A schema's `examples` is a
                    // list, and a 2.0 response's map holds values: both are data.
                    if k == "examples"
                        && is_data(key, k)
                        && !self.layout.v20
                        && let Value::Object(examples) = c
                    {
                        for (name, example) in examples.iter_mut() {
                            if let Some(r) = example.as_object().and_then(|e| self.external_ref(e)) {
                                let at = join(&join(ptr, k), name);
                                *example =
                                    fetch(&r, self.base, self.cache, self.diags, &at).unwrap_or_else(|| json!({}));
                                changed = true;
                            }
                        }
                        continue;
                    }
                    if !is_data(key, k) && !k.starts_with("x-") {
                        changed |= self.run(c, key, k, &join(ptr, k));
                    }
                }
            }
            Value::Array(a) => {
                // Elements live in the array named `key` (`parameters: [...]`).
                for (i, c) in a.iter_mut().enumerate() {
                    changed |= self.run(c, key, key, &join(ptr, &i.to_string()));
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
        changed
    }

    /// Returns the `$ref` of `o` when it refers to another file.
    fn external_ref(&self, o: &Map<String, Value>) -> Option<String> {
        o.keyword(Member::Ref).and_then(Value::as_str).filter(|r| self.base.is_external(r)).map(String::from)
    }

    /// Names of the component that contains the target of `r`. It is fetched once.
    fn component(&mut self, r: &str, kind: &'static str, ptr: &Pointer) -> Option<String> {
        let key = canonical_key(r, self.base);
        if let Some((k, name)) = self.names.get(&key)
            && *k == kind
        {
            return Some(name.clone());
        }
        let target = fetch(r, self.base, self.cache, self.diags, ptr)?;
        let stem = r
            .rsplit(['/', '#'])
            .find(|t| !t.is_empty())
            .map_or("External", |t| t.trim_end_matches(".yaml").trim_end_matches(".yml").trim_end_matches(".json"))
            .to_owned();
        let taken = |n: &str, h: &Self| {
            h.names.values().any(|(k, x)| *k == kind && x == n) || h.existing.iter().any(|(k, x)| k == kind && x == n)
        };
        let mut name = stem.clone();
        let mut i = 2;
        while taken(&name, self) {
            name = format!("{stem}{i}");
            i += 1;
        }
        self.names.insert(key, (kind, name.clone()));
        self.new.push((kind, name.clone(), target));
        Some(name)
    }
}

/// Where bundled components go. That is `components.<kind>` from 3.0 on and the own top-level sections of 2.0 before.
/// The 2.0 to 3.0 upgrade moves those. So a ref written here still resolves after it.
#[derive(Debug, Clone, Copy)]
struct Layout {
    v20: bool,
}

impl Layout {
    fn of(root: &Value) -> Self {
        Self { v20: root.has(Member::Swagger) }
    }

    /// Returns JSON pointer of the section containing `kind`; `None` when the version has none.
    fn section(self, kind: &str) -> Option<Pointer> {
        match (self.v20, kind) {
            (false, _) => Some(join(&Pointer::from_escaped("/components"), kind)),
            (true, "schemas") => Some(Pointer::from_escaped("/definitions")),
            (true, "parameters" | "responses") => Some(join(&Pointer::root(), kind)),
            (true, _) => None,
        }
    }

    /// Returns `$ref` to component `name` of `kind`.
    fn reference(self, kind: &str, name: &str) -> String {
        let section = self.section(kind).unwrap_or_else(|| join(&Pointer::from_escaped("/components"), kind));
        format!("#{}", join(&section, name))
    }

    /// Returns the section that contains `kind` in the document at `root`. It is created when missing.
    fn section_mut<'d>(self, root: &'d mut Value, kind: &str) -> Option<&'d mut Map<String, Value>> {
        let section = self.section(kind)?;
        let mut cur = root;
        for token in section.tokens() {
            cur = cur.as_object_mut()?.entry(token).or_insert(json!({}));
        }
        cur.as_object_mut()
    }
}

/// Returns `components.<kind>` of the document at `root`. It is created when missing.
fn components_mut<'d>(root: &'d mut Value, kind: &str) -> Option<&'d mut Map<String, Value>> {
    let components = root.as_object_mut()?.entry(Member::Components.as_str()).or_insert(json!({}));
    components.as_object_mut()?.entry(kind).or_insert(json!({})).as_object_mut()
}

#[cfg(test)]
#[expect(clippy::disallowed_methods, reason = "tests set up files of their own")]
mod tests {
    use super::*;

    /// A reference by a scheme that the bundler does not fetch is an error, and the `$ref` is dropped.
    #[test]
    fn a_reference_by_another_scheme_is_an_error() {
        let root = json!({"openapi": "3.2.0", "components": {"schemas": {"A": {"$ref": "ftp://example.com/a.json"}}}});
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(None), &mut d);
        assert!(
            d.iter().any(|x| x.message.contains("the scheme of `ftp://example.com/a.json` is not supported")),
            "{d:?}"
        );
        assert!(out["components"]["schemas"]["A"].get("$ref").is_none());
    }

    #[test]
    fn bundles_external_files() {
        let dir = std::env::temp_dir().join(format!("honig-bundle-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(
            dir.join("sub").join("order.yaml"),
            "Order:\n  type: object\n  properties:\n    tag: {$ref: '#/Tag'}\nTag: {type: string}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("resp.yaml"),
            "description: ok\ncontent:\n  application/json:\n    schema: {$ref: 'sub/order.yaml#/Order'}\n",
        )
        .unwrap();
        let root = json!({
            "openapi": "3.2.0",
            "paths": {"/p": {"get": {"responses": {"200": {"$ref": "resp.yaml"}}}}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out["paths"]["/p"]["get"]["responses"]["200"]["$ref"], "#/components/responses/resp");
        let schema = &out["components"]["responses"]["resp"]["content"]["application/json"]["schema"];
        assert_eq!(schema["$ref"], "#/components/schemas/Order");
        assert_eq!(out["components"]["schemas"]["Order"]["properties"]["tag"]["$ref"], "#/components/schemas/Tag");
        assert_eq!(out["components"]["schemas"]["Tag"]["type"], "string");
        std::fs::remove_dir_all(dir).ok();
    }

    /// One file per resource and per schema as a hand-written description grows. The bundle is the single file that
    /// it was split from with the version and component names.
    #[test]
    fn a_v20_description_bundles_into_its_own_sections() {
        let dir = std::env::temp_dir().join(format!("honig-bundle-v20-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Order.yaml"), "type: object\nproperties:\n  name: {type: string}\n").unwrap();
        std::fs::write(dir.join("parameters.yaml"), "limit: {name: limit, in: query, type: integer}\n").unwrap();
        let root = json!({
            "swagger": "2.0",
            "paths": {"/orders": {"get": {
                "parameters": [{"$ref": "parameters.yaml#/limit"}],
                "responses": {"200": {"description": "ok", "schema": {"$ref": "Order.yaml"}}}
            }}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        let get = &out["paths"]["/orders"]["get"];
        // The own sections of 2.0. The 2.0 to 3.0 upgrade moves them with their refs.
        assert_eq!(get["parameters"][0]["$ref"], "#/parameters/limit");
        assert_eq!(get["responses"]["200"]["schema"]["$ref"], "#/definitions/Order");
        assert_eq!(out["parameters"]["limit"]["name"], "limit");
        assert_eq!(out["definitions"]["Order"]["properties"]["name"]["type"], "string");
        assert_eq!(out.get("components"), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_split_description_bundles_back_to_its_single_file() {
        let dir = std::env::temp_dir().join(format!("honig-split-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("paths")).unwrap();
        std::fs::create_dir_all(dir.join("schemas")).unwrap();
        let comment = "type: object\nproperties:\n  replies: {type: array, items: {$ref: './Comment.yaml'}}\n";
        std::fs::write(dir.join("schemas").join("Comment.yaml"), comment).unwrap();
        let page = "type: object\nproperties:\n  items: {type: array, items: {$ref: './Comment.yaml'}}\n";
        std::fs::write(dir.join("schemas").join("Page.yaml"), page).unwrap();
        std::fs::write(
            dir.join("paths").join("comments.yaml"),
            "/comments/{id}:\n  get:\n    responses:\n      '200':\n        description: ok\n        content:\n          application/json:\n            schema: {$ref: '../schemas/Page.yaml'}\n",
        )
        .unwrap();
        let split = json!({
            "openapi": "3.1.0",
            "paths": {"/comments/{id}": {"$ref": "./paths/comments.yaml#/~1comments~1{id}"}},
            "components": {"schemas": {
                "Comment": {"$ref": "./schemas/Comment.yaml"},
                "Page": {"$ref": "./schemas/Page.yaml"}
            }}
        });
        let single = json!({
            "openapi": "3.1.0",
            "paths": {"/comments/{id}": {"get": {"responses": {"200": {"description": "ok", "content": {
                "application/json": {"schema": {"$ref": "#/components/schemas/Page"}}
            }}}}}},
            "components": {"schemas": {
                "Comment": {"type": "object", "properties": {"replies": {"type": "array", "items": {"$ref": "#/components/schemas/Comment"}}}},
                "Page": {"type": "object", "properties": {"items": {"type": "array", "items": {"$ref": "#/components/schemas/Comment"}}}}
            }}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(split, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, single);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn joins_refs_against_urls_and_paths() {
        assert_eq!(join_ref("https://a.io/x/y/spec.yaml", "../s/P.yaml"), "https://a.io/x/s/P.yaml");
        assert_eq!(join_ref("https://a.io/x/spec.yaml", "./P.yaml"), "https://a.io/x/P.yaml");
        assert_eq!(join_ref("https://a.io/x/spec.yaml", "/abs/P.yaml"), "https://a.io/abs/P.yaml");
        assert_eq!(join_ref("dir/spec.yaml", "P.yaml"), "dir/P.yaml");
    }

    #[test]
    fn shares_external_parameters_and_adopts_sections() {
        let dir = std::env::temp_dir().join(format!("honig-params-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("params")).unwrap();
        std::fs::write(
            dir.join("params").join("lang.yaml"),
            "name: lang\nin: query\nschema: {type: string, enum: [en, de]}\n",
        )
        .unwrap();
        std::fs::write(dir.join("params").join("_index.yaml"), "lang: {$ref: './lang.yaml'}\n").unwrap();
        let root = json!({
            "openapi": "3.2.0",
            "components": {"parameters": {"$ref": "params/_index.yaml"}},
            "paths": {
                "/a": {"get": {"parameters": [{"$ref": "params/lang.yaml"}], "responses": {}}},
                "/b": {"get": {"parameters": [{"$ref": "./params/lang.yaml"}], "responses": {}}}
            }
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        // One component adopted under its declared name and shared by both operations.
        assert_eq!(out["components"]["parameters"].as_object().unwrap().len(), 1);
        assert_eq!(out["components"]["parameters"]["lang"]["name"], "lang");
        for p in ["/a", "/b"] {
            assert_eq!(out["paths"][p]["get"]["parameters"][0]["$ref"], "#/components/parameters/lang");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    /// A component that is one file takes its declared name, and other references to the file use it. An external
    /// request body becomes a request body component.
    #[test]
    fn a_component_file_keeps_its_name_and_a_request_body_becomes_a_component() {
        let dir = files("adopt", &[("order.yaml", "type: object\n"), ("new-order.yaml", "content: {}\n")]);
        let root = json!({
            "openapi": "3.2.0",
            "components": {"schemas": {"Order": {"$ref": "order.yaml"}}},
            "paths": {"/orders": {"post": {"requestBody": {"$ref": "new-order.yaml"}, "responses": {"200": {
                "description": "ok", "content": {"application/json": {"schema": {"$ref": "order.yaml"}}}}}}}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out["components"]["schemas"], json!({"Order": {"type": "object"}}));
        let post = &out["paths"]["/orders"]["post"];
        assert_eq!(
            post["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/Order"
        );
        assert_eq!(post["requestBody"]["$ref"], "#/components/requestBodies/new-order");
        std::fs::remove_dir_all(dir).ok();
    }

    /// An external media type is inlined. When it refers on to another file, the next pass inlines that one.
    #[test]
    fn a_media_type_that_refers_on_is_inlined_in_the_next_pass() {
        let dir = files(
            "chain",
            &[("media/sku.yaml", "$ref: plain.yaml\n"), ("media/plain.yaml", "schema: {type: string}\n")],
        );
        let param = json!({"name": "sku", "in": "query", "content": {"text/plain": {"$ref": "media/sku.yaml"}}});
        let root = json!({"openapi": "3.2.0", "paths": {"/products": {"get": {
            "parameters": [param], "responses": {"204": {"description": "ok"}}}}}});
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        let content = &out["paths"]["/products"]["get"]["parameters"][0]["content"];
        assert_eq!(content["text/plain"], json!({"schema": {"type": "string"}}), "{out:#}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// An external Example Object in the `examples` map of a parameter or a media type is inlined. A schema's
    /// `examples` list is data: an item shaped like a reference stays as it is.
    #[test]
    fn an_external_example_is_inlined_and_a_schema_example_stays_data() {
        let dir = files("examples", &[("examples/sku.yaml", "summary: A jar\nvalue: ACA-0042\n")]);
        let reference = json!({"$ref": "examples/sku.yaml"});
        let param = json!({"name": "sku", "in": "query", "schema": {"type": "string"}, "examples": {"jar": reference}});
        let schema = json!({"type": "object", "examples": [reference]});
        let root = json!({"openapi": "3.2.0", "paths": {"/products": {"post": {
            "parameters": [param],
            "requestBody": {"content": {"application/json": {"schema": schema, "examples": {"jar": reference}}}},
            "responses": {"204": {"description": "ok"}}}}}});
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        let jar = json!({"summary": "A jar", "value": "ACA-0042"});
        let post = &out["paths"]["/products"]["post"];
        assert_eq!(post["parameters"][0]["examples"]["jar"], jar, "{out:#}");
        let media = &post["requestBody"]["content"]["application/json"];
        assert_eq!(media["examples"]["jar"], jar, "{out:#}");
        assert_eq!(media["schema"]["examples"], json!([reference]), "{out:#}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// A URL that no server answers is an error.
    #[test]
    fn a_download_without_a_server_is_an_error() {
        assert!(download("http://127.0.0.1:9/order.yaml").is_err());
    }

    /// A fresh directory with `files` as (path, text).
    fn files(test: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("honig-{test}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn files_of_one_name_in_three_folders_get_numbered_names() {
        let dir = files(
            "numbered",
            &[
                ("a/Order.yaml", "type: string"),
                ("b/Order.yaml", "type: integer"),
                ("c/Order.yaml", "type: boolean"),
                ("a/lang.yaml", "{name: a, in: query, schema: {type: string}}"),
                ("b/lang.yaml", "{name: b, in: query, schema: {type: string}}"),
                ("c/lang.yaml", "{name: c, in: query, schema: {type: string}}"),
            ],
        );
        let op = |d: &str| {
            json!({"parameters": [{"$ref": format!("{d}/lang.yaml")}], "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {"$ref": format!("{d}/Order.yaml")}}}}}})
        };
        let root = json!({
            "openapi": "3.2.0",
            "paths": {"/a": {"get": op("a")}, "/b": {"get": op("b")}, "/c": {"get": op("c")}},
            "components": {"parameters": {"lang": {"name": "own", "in": "query"}}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        let names = |kind: &str| -> Vec<&String> { out["components"][kind].as_object().unwrap().keys().collect() };
        assert_eq!(names("schemas"), ["Order", "Order2", "Order3"]);
        assert_eq!(names("parameters"), ["lang", "lang2", "lang3", "lang4"], "`lang` was in use already");
        assert_eq!(out["components"]["parameters"]["lang"]["name"], "own");
        std::fs::remove_dir_all(dir).ok();
    }

    /// A `$ref` inside an `x-` extension is no Reference Object: it is not loaded. A file that does not load is
    /// reported at the `$ref` that names it.
    #[test]
    fn an_extension_ref_is_not_loaded_and_a_missing_file_is_reported_at_its_ref() {
        let dir = files("extension-ref", &[]);
        let root = json!({
            "openapi": "3.0.3",
            "paths": {"/products": {"get": {
                "x-examples": {"listed": {"$ref": "./examples/listed.json"}},
                "parameters": [{"$ref": "./parameters/missing.yaml"}],
                "responses": {"200": {"description": "ok"}}}}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        let at: Vec<&str> = d.iter().map(|x| x.pointer.as_str()).collect();
        assert_eq!(at, ["/paths/~1products/get/parameters/0"], "{d:?}");
        assert_eq!(out["paths"]["/products"]["get"]["x-examples"]["listed"]["$ref"], "./examples/listed.json");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_external_header_becomes_a_component_and_an_anchor_resolves() {
        let dir = files(
            "header",
            &[
                ("rate.yaml", "{schema: {type: integer}}"),
                ("defs.yaml", "$defs: {a: {type: string}, b: {$anchor: id, type: integer, minimum: 1}}"),
            ],
        );
        let root = json!({
            "openapi": "3.2.0",
            "paths": {"/a": {"get": {"responses": {"200": {"description": "ok",
                "headers": {"X-Rate": {"$ref": "rate.yaml"}},
                "content": {"application/json": {"schema": {"$ref": "defs.yaml#id"}}}}}}}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(d.is_empty(), "{d:?}");
        let response = &out["paths"]["/a"]["get"]["responses"]["200"];
        assert_eq!(response["headers"]["X-Rate"]["$ref"], "#/components/headers/rate");
        let schema = &response["content"]["application/json"]["schema"]["$ref"];
        let name = schema.as_str().unwrap().rsplit('/').next().unwrap();
        assert_eq!(out["components"]["schemas"][name]["minimum"], 1, "{out:#}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn external_security_schemes_of_one_name_get_numbered_names() {
        let scheme = "components: {securitySchemes: {key: {type: apiKey, name: k, in: header}}}";
        let dir = files("schemes", &[("a.yaml", scheme), ("b.yaml", scheme), ("c.yaml", scheme)]);
        let root = json!({
            "openapi": "3.2.0",
            "security": [
                {"a.yaml#/components/securitySchemes/key": []},
                {"b.yaml#/components/securitySchemes/key": []},
                {"c.yaml#/components/securitySchemes/key": []}
            ],
            "components": {"securitySchemes": {"key": {"type": "http", "scheme": "basic"}}}
        });
        let mut d = Diagnostics::default();
        let out = bundle_with(root, Base::new(Some(&dir)), &mut d);
        assert!(!d.has_errors(), "{d:?}");
        let names: Vec<&String> =
            out["security"].as_array().unwrap().iter().flat_map(|r| r.as_object().unwrap().keys()).collect();
        assert_eq!(names, ["key2", "key3", "key4"]);
        std::fs::remove_dir_all(dir).ok();
    }
}
