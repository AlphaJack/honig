//! Rust code emission. Output is a module directory (`mod.rs` + submodules)
//! that lives inside the user's crate.
//!
//! A spec type named like a prelude item (`String`, `Result`, `Option`) gets the keyword escape
//! (`names::type_name`), or a suffix as a shared response type (`names::off_prelude`). So it cannot shadow it.
//! Text from the spec only reaches code through `lit()` (string literals) or
//! sanitized identifiers.

pub(crate) mod asyncapi;
mod builder;
mod checks;
mod http;
mod jobs;
pub(crate) mod macro_text;
pub(crate) mod names;
pub(crate) mod needs;
mod print;
mod raw_text;
mod rustdoc;
mod sides;
mod space;
pub(crate) mod syntax;
mod types;

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::quote;

#[cfg(feature = "scaffold")]
pub use http::scaffold::Scaffold;

use crate::error::Error;
use crate::ir::Api;
use crate::ir::names::Name;
use crate::ir::types::{Kind, Leaf, Ty, TypeSpace};
use crate::json::{Member, Pointer, join};
use sides::Sides;
use space::Space;

/// Version of Honig the generated code needs: always the generator's own.
pub const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What only Rust output needs. It comes from the `Cargo.toml` of the target crate.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    /// [`Settings::derives`](crate::settings::Settings::derives).
    pub derives: Vec<(String, Vec<String>)>,
    /// Libraries the target crate provides for string formats.
    pub libs: crate::settings::FormatLibs,
    /// The crate is a binary: items are `pub(crate)` and may go unused.
    pub binary: bool,
    /// [`BuildOptions::crates`](crate::ir::BuildOptions::crates).
    pub crates: Vec<String>,
}

/// What a generated item declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ItemKind {
    /// The module of an operation.
    Operation,
    /// The module of the tags, one module per tag.
    Tags,
    /// An object schema, or a constant one.
    Struct,
    /// An enum of strings or integers.
    Enum,
    /// A `oneOf` or `anyOf`.
    Union,
    /// A string or a number with limits, or a type with checks of its own.
    Newtype,
    /// Another type under a name of its own.
    Alias,
}

impl ItemKind {
    /// Returns the kind in lowercase: `operation`, `tags`, `struct`, `enum`, `union`, `newtype` or `alias`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operation => "operation",
            Self::Tags => "tags",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Union => "union",
            Self::Newtype => "newtype",
            Self::Alias => "alias",
        }
    }
}

/// An item of a generated file that the description declares: a type or an operation, where it starts and the pointer
/// of what declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Item {
    /// The file, such as `types.rs`.
    pub file: String,
    /// The Rust name of the item.
    pub name: String,
    /// What it declares.
    pub kind: ItemKind,
    /// The line of the file where its first item starts, from 1.
    pub line: usize,
    /// The last line of its last item.
    pub end: usize,
    /// The pointer of its schema or operation. `None` for a type that Honig derives from another one.
    pub pointer: Option<Pointer>,
}

/// The tokens of a part of a file, led by the item that they declare, if any.
pub(crate) type Part = (Option<Entry>, TokenStream);

/// An [`Item`] before it is printed: without its file and line.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: String,
    pub kind: ItemKind,
    pub pointer: Option<Pointer>,
}

/// The method of an operation as your `impl` of the server trait writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handler {
    /// The name of the method.
    pub name: String,
    pub server_trait: &'static str,
    /// The method with a `todo!()` body, indented to paste into the `impl`.
    pub code: String,
}

/// Returns the handler of each operation that the server serves. None without the server.
pub(crate) fn handlers(api: &Api, opts: &super::Options) -> Result<Vec<Handler>, Error> {
    let served = api.http.operations.iter().filter(|op| selects(opts, op) != Some(false));
    served
        .filter(|_| opts.server.is_some())
        .map(|op| {
            let method = http::api_handler(op);
            let server_trait = http::server_trait(op);
            // The first and last line of the `impl` are cut: only the method is printed.
            let printed = print::print("handler", quote!(impl Api for Server { #method }), false)?;
            let lines: Vec<&str> = printed.lines().collect();
            let code = lines.get(1..lines.len().saturating_sub(1)).unwrap_or_default().join("\n");
            Ok(Handler { name: syntax::snake_ident(&op.name).to_string(), server_trait, code })
        })
        .collect()
}

/// Returns what only the emitter sees in a description it can generate: the required headers of error responses.
pub(crate) fn warnings(api: &Api, opts: &super::Options) -> Vec<crate::diag::Diagnostic> {
    if opts.server.is_none() {
        return vec![];
    }
    let mut warnings = http::unset_error_headers(api);
    warnings.extend(asyncapi::ws::server::numbered_handlers(api));
    warnings
}

/// Every file of a generated module and what it contains. The book lists them on its Generated module page, and its
/// test checks the list against a generated module.
#[cfg(test)]
pub(crate) const FILES: [(&str, &str); 7] = [
    (
        "mod.rs",
        "The root of the module, or `<output>.rs` with `mod_rs = false`. It declares the other files and re-exports the items of Honig that the generated signatures refer to, the server and the client.",
    ),
    ("types.rs", "The schemas of the description as Rust types: structs, enums and newtypes."),
    ("operations.rs", "One module per operation with its `Params`, its `Response` enum and their body types."),
    (
        "channels.rs",
        "With text or binary messages on an AsyncAPI channel: their enums, and the functions that turn them into frames and back.",
    ),
    ("server.rs", "The `Api` trait with one method per operation, the router and the `Server` of this API."),
    (
        "client.rs",
        "The `Client` with one method per operation, and the `WebhookClient` when the description has webhooks.",
    ),
    ("tests.rs", "With `tests = true`: a test that decodes each example of the description into its type."),
];

/// The files of a generated module, each printed, or the error of a file whose tokens form no Rust file.
#[derive(Debug)]
pub(crate) struct Trees {
    files: Vec<(&'static str, Result<Text, Error>)>,
    /// The crates of [`CRATES`](needs::CRATES) that the files refer to.
    pub(crate) crates: Vec<&'static str>,
    /// What the code around the module needs.
    #[cfg(feature = "scaffold")]
    pub scaffold: Scaffold,
    /// The first line of every file: the `@generated` marker (code review tools collapse such files in diffs).
    header: String,
}

/// Returns whether `opts` selects `op`: `ids` lists it or `tags` lists its first tag. `None` without `operations`: then
/// every operation is generated.
fn selects(opts: &super::Options, op: &crate::ir::http::Operation) -> Option<bool> {
    let selection = opts.operations.as_ref()?;
    let by_tag = op.tags.first().is_some_and(|first| selection.tags.contains(first));
    Some(by_tag || http::listed(&selection.ids, op))
}

/// Returns `api` with only the operations that `operations` selects, and every type that none of them reaches left out.
/// `None` without `operations`: then every one stays.
fn kept(api: &Api, opts: &super::Options) -> Option<Api> {
    use crate::ir::http::OpKind;
    opts.operations.as_ref()?;
    let keeps = |op: &crate::ir::http::Operation| selects(opts, op) == Some(true);
    let mut api = api.clone();
    let parents: BTreeSet<String> = api
        .http
        .operations
        .iter()
        .filter(|op| matches!(op.kind, OpKind::Path) && keeps(op))
        .map(|op| op.name.key())
        .collect();
    api.http.operations.retain(|op| match &op.kind {
        OpKind::Callback { parent, .. } => parents.contains(&parent.key()),
        OpKind::Path | OpKind::Webhook { .. } => keeps(op),
    });
    let (stack, subschemas) = sides::roots(&api, Sides::BOTH, Sides::BOTH);
    let reached = sides::reach(&api, stack, subschemas, true);
    for (def, on) in api.types.defs.iter_mut().zip(reached) {
        if on == Sides::NONE {
            def.kind = Kind::Pending;
            def.rust_type = None;
        }
    }
    Some(api)
}

/// Returns the pointers that the operations of a module filtered by `operations` reach: each operation, the parameters
/// of its path item and every `$ref` they follow. `None` without a list.
pub(crate) fn kept_pointers(root: &serde_json::Value, api: &Api, opts: &super::Options) -> Option<Vec<Pointer>> {
    let kept = kept(api, opts)?;
    let mut out: Vec<Pointer> = Vec::new();
    for op in &kept.http.operations {
        let item = op.pointer.parent().unwrap_or_default();
        out.extend([op.pointer.clone(), join(&item, Member::Parameters.as_str())]);
    }
    let mut next = 0;
    while let Some(at) = out.get(next) {
        let mut refs = Vec::new();
        refs_in(crate::json::pointer(root, at).unwrap_or(&serde_json::Value::Null), &mut refs);
        next += 1;
        for r in refs {
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    Some(out)
}

/// Collects the local `$ref`s in `value` as pointers.
fn refs_in(value: &serde_json::Value, out: &mut Vec<Pointer>) {
    use serde_json::Value;
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                match (key.as_str(), member.as_str().and_then(|r| r.strip_prefix('#'))) {
                    ("$ref", Some(target)) => out.push(Pointer::from_escaped(target)),
                    _ => refs_in(member, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| refs_in(item, out)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Returns how many operations and named types the module has: those that `operations` lists and the types that they
/// reach, or every one.
pub(crate) fn counts(api: &Api, opts: &super::Options) -> (usize, usize) {
    let kept = kept(api, opts);
    let api = kept.as_ref().unwrap_or(api);
    let types = api.types.defs.iter().filter(|d| !matches!(d.kind, Kind::Pending)).count();
    (api.http.operations.len(), types)
}

/// Returns the entries of `ids` that are the `operationId` of no operation of `api`.
pub(crate) fn unknown_operations<'a>(api: &Api, opts: &'a super::Options) -> Vec<&'a str> {
    let listed = |name: &String| api.http.operations.iter().any(|op| http::listed(std::slice::from_ref(name), op));
    opts.operations.iter().flat_map(|s| &s.ids).filter(|n| !listed(n)).map(String::as_str).collect()
}

/// Returns the entries of `tags` that are the first tag of no operation of `api`: they select nothing.
pub(crate) fn unknown_tags<'a>(api: &Api, opts: &'a super::Options) -> Vec<&'a str> {
    let first = |tag: &String| api.http.operations.iter().any(|op| op.tags.first() == Some(tag));
    opts.operations.iter().flat_map(|s| &s.tags).filter(|t| !first(t)).map(String::as_str).collect()
}

/// Returns the operations without a tag that `ids` does not list, when `tags` lists a tag: no tag can select them, and
/// `ids` cannot select one without an `operationId`.
pub(crate) fn untagged(api: &Api, opts: &super::Options) -> Vec<crate::diag::Diagnostic> {
    use crate::ir::http::OpKind;
    if opts.operations.as_ref().is_none_or(|s| s.tags.is_empty()) {
        return vec![];
    }
    api.http
        .operations
        .iter()
        .filter(|op| op.tags.is_empty() && !matches!(op.kind, OpKind::Callback { .. }))
        .filter(|op| selects(opts, op) == Some(false))
        .map(|op| {
            let message = if op.operation_id.is_some() {
                "this operation has no tag, so `tags` cannot select it. Add it to `ids`"
            } else {
                "this operation has no tag and no `operationId`, so `operations` cannot select it. Give it a tag"
            };
            crate::diag::Diagnostic::warning(&op.pointer, message)
        })
        .collect()
}

/// Returns the keys of `derives` that name no generated type: a renamed schema would lose its derive without a word.
pub(crate) fn unknown_derives<'a>(api: &Api, opts: &'a super::Options) -> Vec<&'a str> {
    let known: BTreeSet<String> = api.types.defs.iter().map(|d| names::type_name(&d.name)).collect();
    let keys = opts.rust.derives.iter().map(|(key, _)| key.as_str());
    keys.filter(|key| *key != "*" && !known.contains(*key)).collect()
}

/// Returns the keys of `derives` that name an alias or a checked type: neither declares a type that a derive could go
/// on.
pub(crate) fn underivable<'a>(api: &Api, opts: &'a super::Options) -> Vec<&'a str> {
    let plain = |key: &str| {
        api.types
            .defs
            .iter()
            .any(|d| matches!(d.kind, Kind::Alias(_) | Kind::Checked(_)) && names::type_name(&d.name) == key)
    };
    opts.rust.derives.iter().map(|(key, _)| key.as_str()).filter(|key| plain(key)).collect()
}

/// Returns `types` with each field that [`space::boxed_fields`] picks in a `Box`, `None` when it picks none.
fn with_boxed_fields(types: &TypeSpace) -> Option<TypeSpace> {
    let fields = space::boxed_fields(types);
    if fields.is_empty() {
        return None;
    }
    let mut t = types.clone();
    for (i, field) in fields {
        if let Kind::Struct(s) = &mut t.defs[i].kind {
            let f = &mut s.fields[field];
            f.ty = Ty::Indirect(Box::new(std::mem::replace(&mut f.ty, Ty::Leaf(Leaf::Unit))));
        }
    }
    Some(t)
}

pub(crate) fn trees(api: &Api, opts: &super::Options) -> Trees {
    let kept = kept(api, opts);
    let api = kept.as_ref().unwrap_or(api);
    // A type that its aliases refer to gets the name they share, and a large field and the largest variant of a union a
    // box. All change before anything is emitted, so every file sees the same type.
    let with_boxes = with_boxed_fields(&api.types);
    let fields_boxed = with_boxes.as_ref().unwrap_or(&api.types);
    let (renamed, boxed) = {
        let space = Space::new(fields_boxed, &opts.rust.libs);
        (types::shared_names(&space, &types::aliases(&space, &opts.rust.derives)), types::boxed_variants(&space))
    };
    let mut owned = None;
    let types = if renamed.is_empty() && boxed.is_empty() {
        fields_boxed
    } else {
        let mut t = fields_boxed.clone();
        for (id, name) in renamed {
            t.defs[id.index()].name = name;
        }
        for (i, variant) in boxed {
            if let Kind::Union(u) = &mut t.defs[i].kind {
                let v = &mut u.variants[variant];
                v.ty = Ty::Indirect(Box::new(std::mem::replace(&mut v.ty, Ty::Leaf(Leaf::Unit))));
            }
        }
        owned.insert(t)
    };
    let mut space = Space::new(types, &opts.rust.libs);
    // A box can make two unions identical: the files find their aliases again in the types as emitted.
    let aliases = types::aliases(&space, &opts.rust.derives);
    space.set_sides(sides::sides(api, opts), sides::built(api, opts), &aliases);
    let space = &space;
    let examples = opts.tests.then(|| http::tests(api, space)).flatten();
    let (attrs, modules) = root(api, opts, examples.is_some());
    let (binary, aliases) = (opts.rust.binary, &aliases);
    // Each file emits and prints on a thread of its own. Tokens cannot move from one thread to another: a thread
    // returns its text and the names of Honig that it refers to.
    let mut files: Vec<(&'static str, Emit<'_>)> = vec![
        ("types.rs", Box::new(|| types::emit(api, space, aliases, opts))),
        ("operations.rs", Box::new(|| http::operations(api, space, opts))),
    ];
    if asyncapi::ws::channels::has_items(api) {
        let (server, client) = (opts.server.is_some(), opts.client.is_some());
        files.push(("channels.rs", Box::new(move || vec![(None, asyncapi::ws::channels::emit(api, server, client))])));
    }
    if opts.server.is_some() {
        files.push(("server.rs", Box::new(|| vec![(None, http::server(api, space, aliases, opts))])));
    }
    if opts.client.is_some() {
        files.push(("client.rs", Box::new(|| vec![(None, http::client(api, space, opts))])));
    }
    let mut printed = jobs::each(&files, |(name, emit)| print_file(name, emit(), binary));
    printed.extend(examples.map(|tokens| print_file("tests.rs", vec![(None, tokens)], binary)));
    let (mut used, mut declared, mut crates) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for (_, _, names) in &printed {
        used.extend(names.honig.iter().cloned());
        crates.extend(names.crates.iter().copied());
    }
    honig_names(modules.clone(), &mut Names::default(), Some(&mut declared));
    let library: Vec<proc_macro2::Ident> = used.difference(&declared).map(|n| syntax::ident(n)).collect();
    let reexport = (!library.is_empty()).then(|| quote!(pub use ::honig::{#(#library),*};));
    let root = print::print("mod.rs", quote!(#attrs #reexport #modules), binary).map(|code| (code, vec![]));
    let mut files = vec![("mod.rs", root)];
    files.extend(printed.into_iter().map(|(name, code, _)| (name, code)));
    let crates = crates.into_iter().collect();
    let header = format!(
        "{MARKER} from {} {}. Do not edit, rerun `cargo honig generate`.\n",
        one_line(&api.info.title),
        one_line(&api.info.version)
    );
    Trees {
        files,
        crates,
        header,
        #[cfg(feature = "scaffold")]
        scaffold: http::scaffold::scaffold(
            api,
            space,
            aliases,
            &api.http.operations.iter().collect::<Vec<_>>(),
            opts.server.is_some(),
            opts.client.is_some(),
        ),
    }
}

/// Emits the tokens of one file of the module.
type Emit<'a> = Box<dyn Fn() -> Vec<Part> + Sync + 'a>;

/// A file printed: its text and the bytes of each of its entries.
type Text = (String, Vec<(std::ops::Range<usize>, Entry)>);

/// The files of a module as (name, source), and the items of the description in them.
pub(crate) type Files = (Vec<(String, String)>, Vec<Item>);

/// One file of the module: its name, its text and what it refers to.
type Printed = (&'static str, Result<Text, Error>, Names);

/// What a file refers to outside it.
#[derive(Default)]
struct Names {
    /// The names after `::honig::`.
    honig: BTreeSet<String>,
    /// The crates of [`CRATES`](needs::CRATES) that a path starts with.
    crates: BTreeSet<&'static str>,
}

/// Returns the file `name` printed from `tokens`, and the names of Honig that it refers to by `::honig::<name>`: the
/// library items that your code meets in the generated signatures, which `mod.rs` re-exports.
fn print_file(name: &'static str, parts: Vec<Part>, binary: bool) -> Printed {
    let mut used = Names::default();
    for (_, tokens) in &parts {
        honig_names(tokens.clone(), &mut used, None);
    }
    (name, print::print_parts(name, parts, binary), used)
}

/// Adds to `used` each name after `honig ::` in `ts`, but macros and the hidden `__private`, and each crate of
/// [`CRATES`](needs::CRATES) that a path starts with. Adds every identifier of `ts` to `own` when there is one.
fn honig_names(ts: TokenStream, used: &mut Names, mut own: Option<&mut BTreeSet<String>>) {
    use proc_macro2::TokenTree;
    let tokens: Vec<TokenTree> = ts.into_iter().collect();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            TokenTree::Group(g) => honig_names(g.stream(), used, own.as_deref_mut()),
            TokenTree::Ident(id) => {
                if let Some(own) = own.as_deref_mut() {
                    own.insert(id.to_string());
                }
            }
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
        if let Some([TokenTree::Ident(h), TokenTree::Punct(_), TokenTree::Punct(_), TokenTree::Ident(id), rest @ ..]) =
            tokens.get(i..)
            && h == "honig"
            && id != "__private"
            && !matches!(rest.first(), Some(TokenTree::Punct(p)) if p.as_char() == '!')
        {
            used.honig.insert(id.to_string());
        }
        // A path starts at the crate: `value: serde_json::Value`, not `a::serde::Serialize`.
        let starts = print::starts_path(tokens.get(..i).unwrap_or_default());
        if let Some([TokenTree::Ident(c), TokenTree::Punct(a), TokenTree::Punct(_), ..]) = tokens.get(i..)
            && a.as_char() == ':'
            && starts
            && let Some((name, _)) = needs::CRATES.iter().find(|(name, _)| c == name)
        {
            used.crates.insert(name);
        }
    }
}

/// The start of the first line of every generated file: the `@generated` marker (code review tools collapse such files
/// in diffs).
pub(crate) const MARKER: &str = "// @generated by Honig";

/// Returns the files of `trees` as Rust source, each led by the header, and the items that the description declares.
pub(crate) fn print(trees: Trees) -> Result<Files, Error> {
    let header = trees.header;
    let (mut files, mut items) = (vec![], vec![]);
    for (name, text) in trees.files {
        let (code, ranges) = text?;
        // Each range ends with the line break of its last line. The header is one line.
        let (mut line, mut at) = (2, 0);
        for (range, entry) in ranges {
            line += code.get(at..range.start).unwrap_or_default().matches('\n').count();
            let breaks = code.get(range.clone()).unwrap_or_default().matches('\n').count();
            let end = (line + breaks).saturating_sub(1).max(line);
            at = range.start;
            let Entry { name: item, kind, pointer } = entry;
            items.push(Item { file: name.to_owned(), name: item, kind, line, end, pointer });
        }
        files.push((name.to_owned(), format!("{header}{code}")));
    }
    Ok((files, items))
}

/// Returns the generated `mod.rs` as its docs and attributes, then its files and their re-exports, each layer after the
/// one it uses. The re-exports of Honig go between the two.
fn root(api: &Api, opts: &super::Options, tests: bool) -> (TokenStream, TokenStream) {
    let description = api
        .info
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| syntax::inner_docs(&rustdoc::rustdoc(d)));
    let hooks = http::has_hooks(api);
    let client = opts.client.is_some().then(|| {
        let mut names = vec![quote!(Client)];
        names.extend(http::keeps_credentials(api).then(|| quote!(Credentials)));
        names.extend(hooks.then(|| quote!(WebhookClient)));
        names.extend(http::oauth_module(api).map(|_| quote!(oauth)));
        let names = quote!({ #(#names),* });
        // In a binary too, so `api::Client` resolves the same in every crate. `mod.rs` of a binary allows the unused
        // import.
        quote! { pub mod client; pub use client::#names; }
    });
    let server = opts.server.is_some().then(|| {
        let mut names = vec![quote!(Api)];
        // Honig's types typed by the generated `ops::Operation`. They shadow Honig's own names that the root
        // re-exports, so `api::Context` is this API's.
        if api.http.operations.iter().any(http::is_path) || !api.messaging.sockets.is_empty() {
            names.push(quote!(Context, OperationRequest, RejectedRequest, Server));
        }
        if http::sends_problem(api) {
            names.push(quote!(Problem));
        }
        if hooks {
            names.push(quote!(webhooks));
        }
        let names = if names.len() == 1 { quote!(Api) } else { quote!({ #(#names),* }) };
        quote! { pub mod server; pub use server::#names; }
    });
    let test_mod = tests.then(|| quote! { #[cfg(test)] mod tests; });
    let channels = asyncapi::ws::channels::has_items(api).then(|| {
        quote!(
            pub mod channels;
        )
    });
    // The root re-exports the items of Honig that the generated signatures refer to (`trees`), so your code refers to
    // `api::ApiError` as it refers to `api::types`. A binary may refer to none of them there: rustc reports that as an
    // unused import.
    // Clippy leaves the public functions of a library alone, and a binary keeps the same functions.
    let unused = opts.rust.binary.then(|| {
        quote! {
            #![allow(unused_imports, reason = "a binary may refer to the items of Honig by their path in `honig`, and the client or the server by its path")]
            #![allow(clippy::unnecessary_wraps, clippy::missing_const_for_fn, reason = "a binary keeps the functions of a library")]
        }
    });
    // The `#![allow]`s of `syntax::file_allow`, each with its reason, apply to every file of the module.
    let own_types = api.types.defs.iter().any(|d| d.rust_type.is_some());
    // serde decodes the keys of a struct that refuses unknown ones through an enum of its fields: none, for an empty one.
    let fieldless_closed = api
        .types
        .defs
        .iter()
        .any(|d| matches!(&d.kind, Kind::Struct(s) if s.fields.is_empty() && types::denies_unknown(d, s)));
    // The variants of an enum spell the description's values or types, even when they share a word.
    let repeated_words = api.types.defs.iter().any(|d| match &d.kind {
        Kind::StrEnum(vs) => Name::variants_repeat_words(&d.name, vs.iter().map(|v| &v.name)),
        Kind::IntEnum(vs) => Name::variants_repeat_words(&d.name, vs.iter().map(|(n, _)| n)),
        Kind::Union(u) => Name::variants_repeat_words(&d.name, u.variants.iter().map(|v| &v.name)),
        Kind::Struct(_)
        | Kind::Alias(_)
        | Kind::Newtype(_)
        | Kind::JsonText(_)
        | Kind::Const(_)
        | Kind::Checked(_)
        | Kind::Pending => false,
    });
    let allow = syntax::file_allow(api, own_types, fieldless_closed, repeated_words);
    // prettyplease prints the files and its layout differs from that of rustfmt. `rustfmt::skip` on the root makes the
    // `cargo fmt --check` of the crate leave the root and its children alone.
    let attrs = quote! {
        #description
        #![cfg_attr(rustfmt, rustfmt::skip)]
        #allow
        #unused
    };
    let modules = quote! {
        pub mod types;
        pub mod operations;
        #channels
        #server
        #client
        #test_mod
    };
    (attrs, modules)
}

fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use crate::ir::http::OpKind;

    /// A callback stays with the operation that declares it: selecting another operation leaves it out.
    #[test]
    fn a_callback_goes_with_its_operation() {
        let doc = crate::json::Doc::new(serde_json::json!({
            "openapi": "3.2.0",
            "paths": {
                "/orders": {"post": {"operationId": "createOrder",
                    "responses": {"201": {"description": "Created."}},
                    "callbacks": {"shipped": {"{$request.body#/url}": {"post": {"operationId": "orderShipped",
                        "responses": {"204": {"description": "Done."}}}}}}}},
                "/stock": {"get": {"operationId": "getStock", "responses": {"204": {"description": "Done."}}}}
            },
        }));
        let mut d = crate::diag::Diagnostics::default();
        let api = crate::ir::build_with(&doc, &mut d, &crate::ir::BuildOptions::default());
        let opts = crate::emit::Options {
            operations: Some(crate::settings::Selection { ids: vec!["getStock".to_owned()], tags: vec![] }),
            ..crate::emit::Options::default()
        };
        let kept = super::kept(&api, &opts).unwrap();
        assert!(api.http.operations.iter().any(|op| matches!(op.kind, OpKind::Callback { .. })));
        let names: Vec<String> = kept.http.operations.iter().map(|op| op.name.key()).collect();
        assert_eq!(names, ["GetStock"]);
    }
}
