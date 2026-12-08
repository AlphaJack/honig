//! Rust code emission. Output is a module directory (`mod.rs` + submodules)
//! that lives inside the user's crate.
//!
//! A spec type named like a prelude item (`String`, `Result`, `Option`) gets the keyword escape
//! (`names::type_name`), or a suffix as a shared response type (`names::off_prelude`). So it cannot shadow it.
//! Text from the spec only reaches code through `lit()` (string literals) or
//! sanitized identifiers.

mod checks;
mod http;
mod jobs;
pub(crate) mod macro_text;
pub(crate) mod names;
pub(crate) mod needs;
mod print;
mod raw_text;
mod rustdoc;
mod space;
pub(crate) mod syntax;
mod types;

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::quote;

use crate::error::Error;
use crate::ir::Api;
use crate::ir::types::{Kind, Leaf, Ty};
use space::Space;

/// Version of Honig the generated code needs: always the generator's own.
pub const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What only Rust output needs. It comes from the `Cargo.toml` of the target crate.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    /// Extra derives from the settings as (Rust type name or `*`, derive paths).
    pub derives: Vec<(String, Vec<String>)>,
    /// Libraries the target crate provides for string formats.
    pub libs: crate::settings::FormatLibs,
    /// The crate is a binary: items are `pub(crate)` and may go unused.
    pub binary: bool,
    /// The crate's dependencies by name and by package name: an object-form `x-rust-type` refers to one of them.
    pub crates: Vec<String>,
    /// The name that the crate refers to the module by, for the handlers that `generate` prints. `None`: `api`.
    pub module: Option<String>,
}

/// The method of an operation as your `impl` of the server trait writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handler {
    /// The name of the method.
    pub name: String,
    /// The server trait: `Api`, or `webhooks::Api` for a webhook or callback.
    pub server_trait: &'static str,
    /// The method with a `todo!()` body, indented to paste into the `impl`.
    pub code: String,
}

/// Returns the handler of each operation that the server serves. None without the server.
///
/// # Errors
/// Tokens that do not form a Rust file. That is a bug in the generator.
pub(crate) fn handlers(api: &Api, opts: &super::Options) -> Result<Vec<Handler>, Error> {
    let module = opts.rust.module.as_deref().unwrap_or(crate::settings::DEFAULT_MODULE);
    let served = api.http.operations.iter().filter(|op| opts.operations.as_ref().is_none_or(|l| http::listed(l, op)));
    served
        .filter(|_| opts.server)
        .map(|op| {
            let method = http::api_handler(op, module);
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
    if !opts.server {
        return vec![];
    }
    http::unset_error_headers(api)
}

/// Every file of a generated module and what it contains. The book lists them on its Generated module page, and its
/// test checks the list against a generated module.
#[cfg(test)]
pub(crate) const FILES: [(&str, &str); 6] = [
    (
        "mod.rs",
        "The root of the module, or `<output>.rs` with `mod_rs = false`. It declares the other files and re-exports the client, the server and the items of Honig that the generated signatures refer to.",
    ),
    ("types.rs", "The schemas of the description as Rust types: structs, enums and newtypes."),
    ("operations.rs", "One module per operation with its `Params`, its `Response` enum and their body types."),
    (
        "client.rs",
        "The `Client` with one method per operation, and the `WebhookClient` when the description has webhooks.",
    ),
    ("server.rs", "The `Api` trait with one method per operation, the router and the `Server` of this API."),
    (
        "documented_examples.rs",
        "With `tests = true`: a test that decodes each example of the description into its type.",
    ),
];

/// The files of a generated module, each printed, or the error of a file whose tokens form no Rust file.
#[derive(Debug)]
pub(crate) struct Trees {
    files: Vec<(&'static str, Result<String, Error>)>,
    /// The first line of every file: the `@generated` marker (code review tools collapse such files in diffs).
    header: String,
}

/// Returns `api` with only the listed `operations`, and every type that none of them reaches left out. `None` without a
/// list: then every one stays.
fn kept(api: &Api, opts: &super::Options) -> Option<Api> {
    use crate::ir::http::OpKind;
    use crate::ir::types::TypeId;
    let names = opts.operations.as_deref()?;
    let keeps = |op: &crate::ir::http::Operation| http::listed(names, op);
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
    let mut stack: Vec<TypeId> = Vec::new();
    let mut subschemas: Vec<usize> = Vec::new();
    for op in &api.http.operations {
        let contents = op.body.iter().flat_map(|b| &b.contents).chain(op.responses.iter().flat_map(|r| &r.contents));
        let headers = op.responses.iter().flat_map(|r| &r.headers).map(|h| &h.ty);
        for t in op.params.iter().map(|p| &p.ty).chain(contents.map(|c| &c.ty)).chain(headers) {
            crate::ir::types::all_refs(t, &mut stack);
        }
        subschemas.extend(op.params.iter().flat_map(|p| p.constraints.subschemas()));
    }
    let mut reached = vec![false; api.types.defs.len()];
    let mut seen = vec![false; api.types.subschemas.len()];
    loop {
        if let Some(i) = subschemas.pop() {
            if !std::mem::replace(&mut seen[i], true) {
                let (t, c) = &api.types.subschemas[i];
                crate::ir::types::all_refs(t, &mut stack);
                subschemas.extend(c.subschemas());
            }
            continue;
        }
        let Some(id) = stack.pop() else { break };
        if std::mem::replace(&mut reached[id.0], true) {
            continue;
        }
        let kind = &api.types.defs[id.0].kind;
        for t in crate::ir::types::def_types(kind) {
            crate::ir::types::all_refs(t, &mut stack);
        }
        match kind {
            Kind::Checked(c) => subschemas.extend(c.constraints.subschemas()),
            Kind::Struct(s) => subschemas.extend(s.fields.iter().flat_map(|f| f.constraints.subschemas())),
            Kind::Union(u) => subschemas.extend(u.variants.iter().flat_map(|v| v.constraints.subschemas())),
            Kind::Alias(_)
            | Kind::Newtype(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Const(_)
            | Kind::Pending => {}
        }
    }
    for (def, reached) in api.types.defs.iter_mut().zip(reached) {
        if !reached {
            def.kind = Kind::Pending;
            def.rust_type = None;
        }
    }
    Some(api)
}

/// Returns the pointers that the operations of a module filtered by `operations` reach: each operation, the parameters
/// of its path item and every `$ref` they follow. `None` without a list.
pub(crate) fn kept_pointers(root: &serde_json::Value, api: &Api, opts: &super::Options) -> Option<Vec<String>> {
    let kept = kept(api, opts)?;
    let mut out: Vec<String> = Vec::new();
    for op in &kept.http.operations {
        let item = op.pointer.rsplit_once('/').map_or("", |(item, _)| item);
        out.extend([op.pointer.clone(), format!("{item}/parameters")]);
    }
    let mut next = 0;
    while let Some(at) = out.get(next) {
        let mut refs = Vec::new();
        refs_in(root.pointer(at).unwrap_or(&serde_json::Value::Null), &mut refs);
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
fn refs_in(value: &serde_json::Value, out: &mut Vec<String>) {
    use serde_json::Value;
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                match (key.as_str(), member.as_str().and_then(|r| r.strip_prefix('#'))) {
                    ("$ref", Some(target)) => out.push(target.to_owned()),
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

/// Returns the names in `operations` that no operation of `api` has, by `operationId` or generated name.
pub(crate) fn unknown_operations<'a>(api: &Api, opts: &'a super::Options) -> Vec<&'a str> {
    let listed = |name: &String| api.http.operations.iter().any(|op| http::listed(std::slice::from_ref(name), op));
    opts.operations.iter().flatten().filter(|n| !listed(n)).map(String::as_str).collect()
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

pub(crate) fn trees(api: &Api, opts: &super::Options) -> Trees {
    let kept = kept(api, opts);
    let api = kept.as_ref().unwrap_or(api);
    // A type that its twins alias gets the name they share, and the largest variant of a union a box. Both change
    // before anything is emitted, so every file sees the same type.
    let (renamed, boxed) = {
        let space = Space::new(&api.types, &opts.rust.libs);
        (types::shared_names(&space, &types::aliases(&space, &opts.rust.derives)), types::boxed_variants(&space))
    };
    let mut owned = None;
    let types = if renamed.is_empty() && boxed.is_empty() {
        &api.types
    } else {
        let mut t = api.types.clone();
        for (i, name) in renamed {
            t.defs[i].name = name;
        }
        for (i, variant) in boxed {
            if let Kind::Union(u) = &mut t.defs[i].kind {
                let v = &mut u.variants[variant];
                v.ty = Ty::Indirect(Box::new(std::mem::replace(&mut v.ty, Ty::Leaf(Leaf::Unit))));
            }
        }
        owned.insert(t)
    };
    let space = Space::new(types, &opts.rust.libs);
    let space = &space;
    // A box can make two unions twins: the files find them again in the types as emitted.
    let aliases = types::aliases(space, &opts.rust.derives);
    let examples = opts.tests.then(|| http::tests(api, space)).flatten();
    let root = root(api, opts, examples.is_some());
    let (binary, aliases) = (opts.rust.binary, &aliases);
    // Each file emits and prints on a thread of its own. Tokens cannot move from one thread to another: a thread
    // returns its text and the names of Honig that it refers to.
    let mut files: Vec<(&'static str, Emit<'_>)> = vec![
        ("types.rs", Box::new(|| types::emit(api, space, aliases, opts))),
        ("operations.rs", Box::new(|| http::operations(api, space, opts))),
    ];
    if opts.client {
        files.push(("client.rs", Box::new(|| http::client(api, space, opts))));
    }
    if opts.server {
        files.push(("server.rs", Box::new(|| http::server(api, space, aliases, opts))));
    }
    let mut printed = jobs::each(&files, |(name, emit)| print_file(name, emit(), binary));
    printed.extend(examples.map(|tokens| print_file("documented_examples.rs", tokens, binary)));
    let (mut used, mut declared) = (BTreeSet::new(), BTreeSet::new());
    for (_, _, names) in &printed {
        used.extend(names.iter().cloned());
    }
    honig_names(root.clone(), &mut BTreeSet::new(), Some(&mut declared));
    let library: Vec<proc_macro2::Ident> = used.difference(&declared).map(|n| syntax::ident(n)).collect();
    let reexport = (!library.is_empty()).then(|| quote!(pub use ::honig::{#(#library),*};));
    let mut files = vec![("mod.rs", print::print("mod.rs", quote!(#root #reexport), binary))];
    files.extend(printed.into_iter().map(|(name, code, _)| (name, code)));
    let header = format!(
        "{MARKER} from {} {}. Do not edit, rerun `cargo honig generate`.\n",
        one_line(&api.info.title),
        one_line(&api.info.version)
    );
    Trees { files, header }
}

/// Emits the tokens of one file of the module.
type Emit<'a> = Box<dyn Fn() -> TokenStream + Sync + 'a>;

/// One file of the module: its name, its text and the names of Honig that it refers to.
type Printed = (&'static str, Result<String, Error>, BTreeSet<String>);

/// Returns the file `name` printed from `tokens`, and the names of Honig that it refers to by `::honig::<name>`: the
/// library items that your code meets in the generated signatures, which `mod.rs` re-exports.
fn print_file(name: &'static str, tokens: TokenStream, binary: bool) -> Printed {
    let mut used = BTreeSet::new();
    honig_names(tokens.clone(), &mut used, None);
    (name, print::print(name, tokens, binary), used)
}

/// Adds to `used` each name after `honig ::` in `ts`, but macros and the hidden `__private`. Adds every identifier of
/// `ts` to `own` when there is one.
fn honig_names(ts: TokenStream, used: &mut BTreeSet<String>, mut own: Option<&mut BTreeSet<String>>) {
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
            used.insert(id.to_string());
        }
    }
}

/// The start of the first line of every generated file: the `@generated` marker (code review tools collapse such files
/// in diffs).
pub(crate) const MARKER: &str = "// @generated by Honig";

/// Returns the files of `trees` as Rust source, each led by the header.
///
/// # Errors
/// Tokens that do not form a Rust file. That is a bug in the generator. The message points to it.
pub(crate) fn print(trees: Trees) -> Result<Vec<(String, String)>, Error> {
    let header = trees.header;
    trees.files.into_iter().map(|(name, code)| Ok((name.to_owned(), format!("{header}{}", code?)))).collect()
}

/// Returns the generated `mod.rs`: the docs of the module, its files and the re-exports that your code refers to.
fn root(api: &Api, opts: &super::Options, tests: bool) -> TokenStream {
    let description = api
        .info
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| syntax::inner_docs(&rustdoc::rustdoc(d)));
    let hooks = http::has_hooks(api);
    let client = opts.client.then(|| {
        let mut names = vec![quote!(Client)];
        names.extend(http::keeps_credentials(api).then(|| quote!(Credentials)));
        names.extend(hooks.then(|| quote!(WebhookClient)));
        names.extend(http::oauth_module(api).map(|_| quote!(oauth)));
        let names = quote!({ #(#names),* });
        // In a binary too, so `api::Client` resolves the same in every crate. `mod.rs` of a binary allows the unused
        // import.
        quote! { pub mod client; pub use client::#names; }
    });
    let server = opts.server.then(|| {
        let mut names = vec![quote!(Api)];
        // Honig's types typed by the generated `ops::Operation`. They shadow Honig's own names that the root
        // re-exports, so `api::Context` is this API's.
        if api.http.operations.iter().any(http::is_path) {
            names.push(quote!(Context, OperationRequest, Rejection, Server));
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
    let test_mod = tests.then(|| quote! { #[cfg(test)] mod documented_examples; });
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
    // The `#![allow]`s of `syntax::file_allow`, each with its reason, apply to every file of the module. Otherwise the
    // code passes strict clippy and rustdoc lint sets.
    let allow = syntax::file_allow(syntax::has_deprecated(api));
    // prettyplease prints the files and its layout differs from that of rustfmt. `rustfmt::skip` on the root makes the
    // `cargo fmt --check` of the crate leave the root and its children alone.
    quote! {
        #description
        #![cfg_attr(rustfmt, rustfmt::skip)]
        #allow
        #unused
        pub mod operations;
        pub mod types;
        #client
        #server
        #test_mod
    }
}

fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}
