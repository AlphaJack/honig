//! The generator as one JavaScript function: the text of a description in, the items of its module out.

use cargo_honig::__private::{RUNTIME_VERSION, generate_files, lines};
use std::collections::BTreeSet;

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use serde_json::{Value, json};
use syn::{Fields, Item, Type};
use wasm_bindgen::prelude::wasm_bindgen;

/// Returns the module generated from `files`, a JSON object of file path to text.
///
/// It is the module that `cargo honig generate` writes for a crate with those files. `Cargo.toml` selects the
/// descriptions, the overlays and the other settings:
///
/// ```json
/// { "files": [{ "name", "code", "items": [{ "kind", "name", "line", "code" }] }], "output": "src/api",
///   "diagnostics": [{ "level", "pointer", "message" }], "operations": 0, "types": 0, "runtime": null,
///   "settings": null }
/// ```
///
/// `files` is empty when a file or a setting has an error. A crate fresh from an example gets `settings`: its
/// `Cargo.toml` with the version and the features of the `honig` dependency that the module needs. In any other crate
/// `runtime` is why that dependency does not fit the module.
#[wasm_bindgen]
#[must_use]
pub fn generate(files: &str) -> String {
    let sources: Vec<(String, String)> = match serde_json::from_str::<serde_json::Map<String, Value>>(files) {
        Ok(map) => map.into_iter().map(|(k, v)| (k, v.as_str().unwrap_or_default().to_owned())).collect(),
        Err(e) => return json!({ "files": [], "diagnostics": [{ "level": "error", "pointer": "", "message": e.to_string() }] }).to_string(),
    };
    let blocking =
        honig_features(&sources).is_some_and(|f| f.iter().any(|f| f == "ureq") && !f.iter().any(|f| f == "reqwest"));
    let settings = sources.iter().find(|(name, _)| name == "Cargo.toml").map(|(_, s)| s.clone());
    let (files, diagnostics, operations, types, yours, output, settings, runtime) = match generate_files(&sources) {
        Ok((g, output, runtime)) => {
            let handlers: Vec<(&str, String)> = g.handlers().map(|(t, c)| (t, c.to_owned())).collect();
            let yours = your_code(&g.files, &handlers, blocking);
            let (output, runtime) = (output.display().to_string(), runtime.map(|e| e.to_string()));
            let mut features = vec!["axum", "reqwest"];
            features.extend(g.runtime_features.iter().filter(|f| !["axum", "reqwest"].contains(f)));
            let settings = settings.and_then(|s| with_runtime(&s, RUNTIME_VERSION, &features));
            let runtime = if settings.is_some() { None } else { runtime };
            (g.files, g.diagnostics, g.operations, g.types, yours, output, settings, runtime)
        }
        Err(d) => (vec![], d, 0, 0, json!({}), String::new(), None, None),
    };
    let files: Vec<Value> = files.iter().map(|(name, code)| file_json(name, code)).collect();
    let pointers: Vec<&str> = diagnostics.0.iter().map(|d| d.pointer.as_str()).collect();
    let lines = diagnostic_lines(&pointers, &sources);
    let diagnostics: Vec<Value> = diagnostics
        .0
        .iter()
        .zip(lines)
        .map(|(d, line)| {
            json!({ "level": format!("{:?}", d.level).to_lowercase(), "pointer": d.pointer, "message": d.message, "line": line })
        })
        .collect();
    json!({ "files": files, "diagnostics": diagnostics, "operations": operations, "types": types, "yours": yours, "output": output, "runtime": runtime, "settings": settings })
        .to_string()
}

/// The line of each of `pointers` in its description: a pointer names the description, unless there is only one.
fn diagnostic_lines(pointers: &[&str], sources: &[(String, String)]) -> Vec<Option<u64>> {
    let descriptions: Vec<&(String, String)> = sources.iter().filter(|(name, _)| name != "Cargo.toml").collect();
    let mut found = vec![None; pointers.len()];
    for (name, text) in &descriptions {
        let own: Vec<usize> = (0..pointers.len())
            .filter(|&i| match pointers[i].split_once('#') {
                Some((file, _)) => file == name,
                None => descriptions.len() == 1,
            })
            .collect();
        if own.is_empty() {
            continue;
        }
        let mine: Vec<&str> = own.iter().map(|&i| pointers[i]).collect();
        for (i, line) in own.into_iter().zip(lines(text, &mine)) {
            found[i] = line;
        }
    }
    found
}

/// Returns `settings` with `name` in the `descriptions` of its first module: after the others with `merge`, else
/// alone. Fails when `settings` does not parse or has no module with a list of descriptions.
#[wasm_bindgen]
pub fn with_description(settings: &str, name: &str, merge: bool) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = settings.parse().map_err(|e| format!("Cargo.toml: {e}"))?;
    let modules = doc["package"]["metadata"]["honig"].as_table_like_mut();
    let list = modules
        .and_then(|m| m.iter_mut().find_map(|(_, module)| module.get_mut("descriptions")?.as_array_mut()))
        .ok_or("Cargo.toml: no module under [package.metadata.honig] lists its descriptions")?;
    if !merge {
        *list = toml_edit::Array::new();
    }
    list.push(name);
    Ok(doc.to_string())
}

/// Returns `settings` with the `honig` dependency at `version` with `features`, when it has neither yet: a crate
/// fresh from an example. Else `None`.
fn with_runtime(settings: &str, version: &str, features: &[&str]) -> Option<String> {
    let mut doc: toml_edit::DocumentMut = settings.parse().ok()?;
    let honig = doc["dependencies"]["honig"].as_inline_table_mut()?;
    let fresh = !honig.contains_key("version") && honig.get("features")?.as_array()?.is_empty();
    if !fresh {
        return None;
    }
    let mut filled = toml_edit::InlineTable::new();
    filled.insert("version", format!("={version}").into());
    filled.insert("features", features.iter().copied().collect::<toml_edit::Array>().into());
    *honig = filled;
    Some(doc.to_string())
}

/// The features of the `honig` dependency of `Cargo.toml`.
fn honig_features(files: &[(String, String)]) -> Option<Vec<String>> {
    let (_, settings) = files.iter().find(|(name, _)| name == "Cargo.toml")?;
    let doc: toml_edit::DocumentMut = settings.parse().ok()?;
    let list = doc.get("dependencies")?.get("honig")?.get("features")?.as_array()?;
    Some(list.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect())
}

/// Returns the files that a crate writes around the module, in the shape of the book's tutorial: `server.rs`
/// implements `Api` and serves it, `client.rs` calls an operation once and `main.rs` runs one of them. `server.rs` and
/// `client.rs` are empty when the module has no such half.
fn your_code(files: &[(String, String)], handlers: &[(&str, String)], blocking: bool) -> Value {
    #[expect(clippy::disallowed_methods, reason = "reads the generated files back to build the code around them")]
    let file = |name: &str| files.iter().find(|(n, _)| n == name).and_then(|(_, c)| syn::parse_file(c).ok());
    let (Some(root), Some(ops)) = (file("mod.rs"), file("operations.rs")) else { return json!({}) };
    let server = file("server.rs");
    let client = file("client.rs");
    let base = base_path(&ops);
    let server = server.as_ref().map_or_else(String::new, |s| server_code(s, handlers, &root_names(&root), &base));
    let client =
        client.as_ref().map_or_else(String::new, |c| client_code(c, &ops, &root_names(&root), &base, blocking));
    json!({ "main.rs": main_code(!server.is_empty(), !client.is_empty()), "server.rs": server, "client.rs": client })
}

/// The identifiers of `tokens`, groups opened.
fn idents(tokens: TokenStream) -> impl Iterator<Item = String> {
    tokens
        .into_iter()
        .flat_map(flatten)
        .filter_map(|t| if let TokenTree::Ident(i) = t { Some(i.to_string()) } else { None })
}

/// The names that `mod.rs` re-exports: what your code reaches as `api::Name`.
fn root_names(root: &syn::File) -> BTreeSet<String> {
    root.items
        .iter()
        .filter_map(|i| if let Item::Use(u) = i { Some(idents(u.to_token_stream())) } else { None })
        .flatten()
        .collect()
}

/// Turns the paths of `server.rs` into the paths of your crate, which imports `api::{self, operations as ops}`.
struct Paths {
    /// What `mod.rs` re-exports: `api::Name`.
    roots: BTreeSet<String>,
    /// The other items of `server.rs`: `api::server::Name`.
    server: BTreeSet<String>,
    /// What `server.rs` imports from `operations`: `ops::Name`.
    ops: BTreeSet<String>,
}

impl Paths {
    /// Returns the paths of the items of `server`, with the names that `root` re-exports.
    fn of(server: &syn::File, roots: &BTreeSet<String>) -> Self {
        let (mut own, mut ops) = (BTreeSet::new(), BTreeSet::new());
        for item in &server.items {
            let (names, set): (Vec<String>, _) = match item {
                Item::Struct(s) => (vec![s.ident.to_string()], &mut own),
                Item::Enum(e) => (vec![e.ident.to_string()], &mut own),
                Item::Type(t) => (vec![t.ident.to_string()], &mut own),
                // A `use` from `operations`, such as the scope enums `{BearerScope, StaffScope}`, one from the runtime,
                // such as `ApiError`, or a `pub use` (also `pub(crate) use` in the module of a crate without a
                // library). A group brings in each of its names.
                Item::Use(u) => {
                    let tree = u.tree.to_token_stream().to_string();
                    let from_ops = tree.starts_with("super :: operations");
                    if !from_ops && !tree.starts_with("honig ::") && matches!(u.vis, syn::Visibility::Inherited) {
                        continue;
                    }
                    let path = ["super", "crate", "self", "operations", "honig"];
                    let names = idents(u.tree.to_token_stream()).filter(|i| !path.contains(&i.as_str())).collect();
                    (names, if from_ops { &mut ops } else { &mut own })
                }
                Item::Const(_)
                | Item::ExternCrate(_)
                | Item::Fn(_)
                | Item::ForeignMod(_)
                | Item::Impl(_)
                | Item::Macro(_)
                | Item::Mod(_)
                | Item::Static(_)
                | Item::Trait(_)
                | Item::TraitAlias(_)
                | Item::Union(_)
                | Item::Verbatim(_)
                | _ => (vec![], &mut own),
            };
            set.extend(names);
        }
        Self { roots: roots.clone(), server: own, ops }
    }

    /// The path that your crate writes in front of `path`, or `None` to keep it.
    fn prefix(&self, path: &mut syn::Path) -> Option<syn::Path> {
        let first = path.segments.first().map_or_else(String::new, |s| s.ident.to_string());
        let single = path.segments.len() == 1;
        if path.leading_colon.is_some() {
            // `::honig::Request` is `api::Request` where the root re-exports it.
            let second = path.segments.iter().nth(1).map_or_else(String::new, |s| s.ident.to_string());
            if first != "honig" || path.segments.len() != 2 || !self.roots.contains(&second) {
                return None;
            }
            path.leading_colon = None;
            path.segments = path.segments.iter().skip(1).cloned().collect();
            return Some(syn::parse_quote!(api));
        }
        if first == "types" || (single && self.roots.contains(&first) && self.server.contains(&first)) {
            Some(syn::parse_quote!(api))
        } else if single && self.ops.contains(&first) {
            Some(syn::parse_quote!(ops))
        } else if single && self.server.contains(&first) {
            Some(syn::parse_quote!(api::server))
        } else {
            None
        }
    }
}

impl syn::visit_mut::VisitMut for Paths {
    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        if let Some(mut prefix) = self.prefix(path) {
            prefix.segments.extend(path.segments.iter().cloned());
            *path = prefix;
        }
        syn::visit_mut::visit_path_mut(self, path);
    }
}

/// The items of `impl api::Api` by group: one type per scheme, the checks, the other methods without a default and the
/// handlers of the operations. Each stub keeps the names of its arguments and is `async fn` where the trait returns a
/// future.
fn api_items(api: &syn::ItemTrait, handlers: &[(&str, String)]) -> [Vec<syn::ImplItem>; 4] {
    let mut groups: [Vec<syn::ImplItem>; 4] = Default::default();
    for item in &api.items {
        match item {
            syn::TraitItem::Type(t) => {
                let name = &t.ident;
                groups[0].push(syn::parse_quote!(type #name = ();));
            }
            syn::TraitItem::Fn(f) if f.default.is_none() => {
                let name = f.sig.ident.to_string();
                let handler = handlers.iter().find(|(t, c)| *t == "Api" && c.contains(&format!("fn {name}(")));
                #[expect(clippy::disallowed_methods, reason = "the generator gives each handler as text")]
                let stub = handler.and_then(|(_, code)| syn::parse_str::<syn::ImplItemFn>(code).ok());
                let mut sig = stub.map_or_else(|| f.sig.clone(), |m| m.sig);
                // `fn f() -> impl Future<Output = T> + Send` is written `async fn f() -> T` in an `impl`.
                if let Some(output) = future_output(&sig.output) {
                    sig.asyncness = Some(syn::token::Async::default());
                    sig.output = syn::parse_quote!(-> #output);
                }
                let group = if handler.is_some() {
                    3
                } else if name.starts_with("verify_") {
                    1
                } else {
                    2
                };
                groups[group].push(syn::parse_quote!(#sig { todo!() }));
            }
            syn::TraitItem::Fn(_)
            | syn::TraitItem::Const(_)
            | syn::TraitItem::Macro(_)
            | syn::TraitItem::Verbatim(_)
            | _ => {}
        }
    }
    groups
}

/// The path of the first server of `operations.rs`, which the routes start with: `/v1` of `https://shop.example.com/v1`.
fn base_path(ops: &syn::File) -> String {
    let template = ops.items.iter().find_map(|i| {
        let Item::Const(c) = i else { return None };
        if c.ident != "SERVERS" {
            return None;
        }
        c.expr.to_token_stream().into_iter().flat_map(flatten).find_map(|t| {
            let TokenTree::Literal(l) = t else { return None };
            l.to_string().strip_prefix('"')?.strip_suffix('"').map(str::to_owned)
        })
    });
    template
        .as_deref()
        .and_then(|t| t.split_once("://"))
        .and_then(|(_, rest)| rest.find('/').and_then(|i| rest.get(i..)).map(|p| p.trim_end_matches('/').to_owned()))
        .filter(|p| !p.contains('{'))
        .unwrap_or_default()
}

/// Returns `server.rs`: `serve` serves the API, then a type for your state and its `impl api::Api` with every item
/// that the trait requires, each group led by a one-line doc.
fn server_code(server: &syn::File, handlers: &[(&str, String)], roots: &BTreeSet<String>, base: &str) -> String {
    use syn::visit_mut::VisitMut;
    let Some(api) = server.items.iter().find_map(|i| {
        if let Item::Trait(t) = i
            && t.ident == "Api"
        {
            Some(t)
        } else {
            None
        }
    }) else {
        return String::new();
    };
    let docs = [
        " One type per security scheme: what its check finds in a valid credential, such as the caller.",
        " Checks a credential: `Some` lets the request in, `None` answers 401.",
        " Answers a request that the server refuses itself: no route, input that does not decode, a handler `Err`.",
        " One method per operation: it returns the operation's response.",
    ];
    let mut groups = api_items(api, handlers);
    for (group, doc) in groups.iter_mut().zip(docs) {
        let attr: syn::Attribute = syn::parse_quote!(#[doc = #doc]);
        match group.first_mut() {
            Some(syn::ImplItem::Type(t)) => t.attrs.insert(0, attr),
            Some(syn::ImplItem::Fn(f)) => f.attrs.insert(0, attr),
            _ => {}
        }
    }
    let items = groups.into_iter().flatten();
    let mut file = fill(
        include_str!("template/server.rs"),
        &[("items", quote::quote!(#(#items)*).to_string()), ("base", base.to_owned())],
    );
    Paths::of(server, roots).visit_file_mut(&mut file);
    space_items(&unparse(file))
}

/// Puts a blank line between the items of an `impl` block, as rustfmt keeps them. A run of `type` items stays together.
fn space_items(code: &str) -> String {
    let mut out = String::new();
    let mut last = "";
    let mut inside = false;
    for line in code.lines() {
        inside = line.starts_with("impl ") || inside && line != "}";
        let item = line.strip_prefix("    ").filter(|l| inside && !l.starts_with([' ', '}', ')']));
        let after = last.trim_start();
        let lead = after.starts_with("///") || after.starts_with("#[") || after.ends_with('{');
        let types = after.starts_with("type ") && item.is_some_and(|l| l.starts_with("type "));
        if item.is_some() && !last.is_empty() && !lead && !types {
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
        last = line;
    }
    out
}

/// Returns `main.rs`: it declares the modules, and with `serve` as its first argument it serves the API, else it calls
/// it once with the client.
fn main_code(served: bool, called: bool) -> String {
    let serve = "server::serve(\"127.0.0.1:3000\").await?;";
    let call = "client::call(\"127.0.0.1:3000\").await?;";
    let (modules, run, doc) = match (served, called) {
        (true, true) => (
            "mod client;\nmod server;",
            format!("if std::env::args().nth(1).as_deref() == Some(\"serve\") {{ {serve} }} else {{ {call} }}"),
            "`cargo run -- serve` serves the API, then `cargo run` in another terminal calls it once.",
        ),
        (true, false) => ("mod server;", serve.to_owned(), "Serves the API on port 3000."),
        (false, _) => ("mod client;", call.to_owned(), "Calls the API on port 3000 once."),
    };
    let parts = [("modules", modules.to_owned()), ("run", run), ("doc", doc.to_owned())];
    unparse(fill(include_str!("template/main.rs"), &parts))
}

/// The operation that a client calls as an example: the first that needs no parameter, else the first. Its name, the
/// arguments of its `Params::new` with the `T` of each `impl Into<T>`, whether its client method takes `Params` and
/// whether its `Response` has `into_result`, which only an operation with a success response has.
struct Example {
    op: syn::Ident,
    args: Vec<(String, Option<Type>)>,
    takes_params: bool,
    into_result: bool,
}

impl Example {
    fn of(operations: &syn::File) -> Option<Self> {
        let all: Vec<Self> = operations
            .items
            .iter()
            .filter_map(|i| {
                if let Item::Mod(m) = i
                    && m.ident != "tags"
                {
                    Self::of_module(m)
                } else {
                    None
                }
            })
            .collect();
        let first = all.iter().position(|e| e.args.is_empty()).unwrap_or(0);
        all.into_iter().nth(first)
    }

    fn of_module(m: &syn::ItemMod) -> Option<Self> {
        let items = &m.content.as_ref()?.1;
        let args = items.iter().find_map(|i| {
            let Item::Impl(imp) = i else { return None };
            if !matches!(&*imp.self_ty, Type::Path(p) if p.path.is_ident("Params")) {
                return None;
            }
            imp.items.iter().find_map(|f| {
                let syn::ImplItem::Fn(f) = f else { return None };
                (f.sig.ident == "new").then(|| {
                    f.sig
                        .inputs
                        .iter()
                        .filter_map(|a| match a {
                            syn::FnArg::Typed(t) => Some((t.pat.to_token_stream().to_string(), into_target(&t.ty))),
                            syn::FnArg::Receiver(_) => None,
                        })
                        .collect()
                })
            })
        })?;
        // An operation whose `Params` has no field is called without an argument.
        let takes_params =
            items.iter().any(|i| matches!(i, Item::Struct(s) if s.ident == "Params" && !s.fields.is_empty()));
        let into_result = items.iter().any(|i| {
            matches!(i, Item::Impl(imp)
                if imp.items.iter().any(|f| matches!(f, syn::ImplItem::Fn(f) if f.sig.ident == "into_result")))
        });
        Some(Self { op: m.ident.clone(), args, takes_params, into_result })
    }
}

/// The `T` of an argument type `impl Into<T>`.
fn into_target(ty: &Type) -> Option<Type> {
    let Type::ImplTrait(imp) = ty else { return None };
    imp.bounds.iter().find_map(|b| {
        let syn::TypeParamBound::Trait(t) = b else { return None };
        let last = t.path.segments.last().filter(|l| l.ident == "Into")?;
        let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
        a.args.iter().find_map(|g| if let syn::GenericArgument::Type(t) = g { Some(t.clone()) } else { None })
    })
}

/// The first `with_` method of `Client` in `client.rs` that takes one value: a credential that the client sends.
fn credential_method(client: &syn::File) -> Option<syn::Ident> {
    client.items.iter().find_map(|i| {
        let Item::Impl(imp) = i else { return None };
        let Type::Path(p) = &*imp.self_ty else { return None };
        if p.path.segments.last().is_none_or(|s| s.ident != "Client") {
            return None;
        }
        imp.items.iter().find_map(|m| {
            let syn::ImplItem::Fn(f) = m else { return None };
            let with = f.sig.ident.to_string().starts_with("with_") && f.sig.inputs.len() == 2;
            with.then(|| f.sig.ident.clone())
        })
    })
}

/// Returns `client.rs`: `run` connects and calls the example operation once. An argument `impl Into<T>` gets
/// `todo!() as T`: `!` itself is no `Into<T>`.
fn client_code(
    client: &syn::File,
    operations: &syn::File,
    roots: &BTreeSet<String>,
    base: &str,
    blocking: bool,
) -> String {
    use syn::visit_mut::VisitMut;
    let Some(example) = Example::of(operations) else { return String::new() };
    let op = &example.op;
    let mut paths = Paths::of(client, roots);
    let args = example.args.iter().map(|(name, into)| match into {
        Some(ty) => {
            let mut ty = ty.clone();
            paths.visit_type_mut(&mut ty);
            quote::quote!(todo!(#name) as #ty)
        }
        None => quote::quote!(todo!(#name)),
    });
    let params = example.takes_params.then(|| quote::quote!(ops::#op::Params::new(#(#args),*)));
    let (key_arg, key_param, with_key, key_doc) = match credential_method(client) {
        Some(c) => {
            let with_key = quote::quote!(.#c(key));
            (quote::quote!(, "secret"), quote::quote!(, key: &str), with_key, " with the credential `key`")
        }
        None => (TokenStream::new(), TokenStream::new(), TokenStream::new(), ""),
    };
    // `ureq` without `reqwest`: a blocking transport. Its future completes in one poll, so the same `async` code runs.
    let transport = if blocking { "honig::UreqTransport" } else { "honig::ReqwestTransport" };
    let parts = [
        ("ops", if example.takes_params { "::{self, operations as ops}" } else { "" }.to_owned()),
        ("key_arg", key_arg.to_string()),
        ("key_doc", key_doc.to_owned()),
        ("key_param", key_param.to_string()),
        ("with_key", with_key.to_string()),
        ("transport", transport.to_owned()),
        ("base", base.to_owned()),
        ("op", op.to_string()),
        ("params", params.map_or_else(String::new, |p| p.to_string())),
        ("into_result", if example.into_result { ".into_result()?" } else { "" }.to_owned()),
    ];
    unparse(fill(include_str!("template/client.rs"), &parts))
}

/// Returns a template of `template/` with each `/*part*/` and `__part__` replaced by its code.
#[expect(
    clippy::disallowed_methods,
    clippy::expect_used,
    reason = "fills a template of this crate with code that parses; the tests fill each one"
)]
fn fill(template: &str, parts: &[(&str, String)]) -> syn::File {
    let code = parts.iter().fold(template.to_owned(), |code, (part, with)| {
        code.replace(&format!("/*{part}*/"), with).replace(&format!("__{part}__"), with)
    });
    syn::parse_file(&code).expect("a filled template parses")
}

/// Prints the items of `file` with a blank line between them, as prettyplease prints them one after the other. A run
/// of `mod x;` or of `use` items stays together.
fn unparse(file: syn::File) -> String {
    let kind = |i: &Item| match i {
        Item::Mod(m) if m.content.is_none() => 1,
        Item::Use(_) => 2,
        Item::Const(_)
        | Item::Enum(_)
        | Item::ExternCrate(_)
        | Item::Fn(_)
        | Item::ForeignMod(_)
        | Item::Impl(_)
        | Item::Macro(_)
        | Item::Mod(_)
        | Item::Static(_)
        | Item::Struct(_)
        | Item::Trait(_)
        | Item::TraitAlias(_)
        | Item::Type(_)
        | Item::Union(_)
        | Item::Verbatim(_)
        | _ => 0,
    };
    let mut out = String::new();
    let mut last = None;
    for item in file.items {
        let k = kind(&item);
        if last.is_some_and(|l| l != k || k == 0) {
            out.push('\n');
        }
        out.push_str(&prettyplease::unparse(&syn::parse_quote!(#item)));
        last = Some(k);
    }
    out
}

/// The `T` of a return type `impl Future<Output = T> + …`.
fn future_output(output: &syn::ReturnType) -> Option<Type> {
    let syn::ReturnType::Type(_, ty) = output else { return None };
    let Type::ImplTrait(imp) = &**ty else { return None };
    imp.bounds.iter().find_map(|b| {
        let syn::TypeParamBound::Trait(t) = b else { return None };
        let last = t.path.segments.last()?;
        let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
        if last.ident != "Future" {
            return None;
        }
        a.args.iter().find_map(|g| {
            if let syn::GenericArgument::AssocType(o) = g
                && o.ident == "Output"
            {
                Some(o.ty.clone())
            } else {
                None
            }
        })
    })
}

/// The tokens of `t`, with the contents of each group in place of the group.
fn flatten(t: TokenTree) -> Vec<TokenTree> {
    if let TokenTree::Group(g) = &t { g.stream().into_iter().flat_map(flatten).collect() } else { vec![t] }
}

/// One item that the page lists: a type, an operation module or another top-level item, with its `impl` blocks.
struct Group {
    kind: &'static str,
    name: String,
    /// The line of the file where the item starts, from 1.
    line: usize,
    code: String,
}

/// Returns a generated file for the page: its name, its code, its items and the names it defines.
#[expect(clippy::disallowed_methods, reason = "reads a generated file back to list its items")]
fn file_json(name: &str, code: &str) -> Value {
    let Ok(file) = syn::parse_file(code) else {
        return json!({ "name": name, "items": [], "definitions": [], "code": code });
    };
    let mut found = vec![];
    definitions(&file.items, "", &mut found);
    json!({ "name": name, "items": items(&file, code), "definitions": found, "code": code })
}

/// Adds each name that `items` define as its path inside the file and the line of the name, such as
/// `pokemon_list::Request` or `Client::pokemon_list`: the page finds a path that you search for with them.
fn definitions(items: &[Item], prefix: &str, out: &mut Vec<Value>) {
    for item in items {
        match item {
            Item::Struct(s) => add(out, prefix, &s.ident),
            Item::Enum(e) => add(out, prefix, &e.ident),
            Item::Type(t) => add(out, prefix, &t.ident),
            Item::Const(c) => add(out, prefix, &c.ident),
            Item::Static(s) => add(out, prefix, &s.ident),
            Item::Fn(f) => add(out, prefix, &f.sig.ident),
            Item::Macro(m) => {
                if let Some(ident) = after_keyword(m.mac.tokens.clone()) {
                    add(out, prefix, &ident);
                }
            }
            Item::Trait(t) => {
                add(out, prefix, &t.ident);
                let inner = format!("{prefix}{}::", t.ident);
                for i in &t.items {
                    match i {
                        syn::TraitItem::Fn(f) => add(out, &inner, &f.sig.ident),
                        syn::TraitItem::Type(t) => add(out, &inner, &t.ident),
                        syn::TraitItem::Const(_) | syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => {}
                    }
                }
            }
            Item::Impl(i) if i.trait_.is_none() => {
                let Type::Path(ty) = &*i.self_ty else { continue };
                let Some(last) = ty.path.segments.last() else { continue };
                let inner = format!("{prefix}{}::", last.ident);
                for i in &i.items {
                    match i {
                        syn::ImplItem::Fn(f) => add(out, &inner, &f.sig.ident),
                        syn::ImplItem::Const(c) => add(out, &inner, &c.ident),
                        syn::ImplItem::Type(_) | syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) | _ => {}
                    }
                }
            }
            Item::Mod(m) => {
                add(out, prefix, &m.ident);
                if let Some((_, content)) = &m.content {
                    definitions(content, &format!("{prefix}{}::", m.ident), out);
                }
            }
            Item::ExternCrate(_)
            | Item::ForeignMod(_)
            | Item::Impl(_)
            | Item::TraitAlias(_)
            | Item::Union(_)
            | Item::Use(_)
            | Item::Verbatim(_)
            | _ => {}
        }
    }
}

/// Adds `ident` under `prefix` to the definitions.
fn add(out: &mut Vec<Value>, prefix: &str, ident: &proc_macro2::Ident) {
    out.push(json!({ "path": format!("{prefix}{ident}"), "line": ident.span().start().line }));
}

/// Returns the top-level items of `file`, printed as `code`. An `impl` or a helper macro joins the type whose name it
/// starts with.
fn items(file: &syn::File, code: &str) -> Vec<Value> {
    let lines: Vec<&str> = code.lines().collect();
    let starts: Vec<usize> = file.items.iter().map(start_line).collect();
    let mut groups: Vec<Group> = vec![];
    let mut pending = vec![];
    for (i, item) in file.items.iter().enumerate() {
        let end = starts.get(i + 1).map_or(lines.len(), |next| next - 1);
        let text = lines[starts[i] - 1..end].join("\n").trim_end().to_owned();
        match define(item) {
            Some((kind, name)) => groups.push(Group { kind, name, line: starts[i], code: text }),
            None => pending.push((owner(item), label(item), starts[i], text)),
        }
    }
    for (name, label, line, text) in pending {
        let base = name.as_deref().map(|n| n.strip_suffix("Variants").unwrap_or(n));
        match groups.iter_mut().find(|g| Some(g.name.as_str()) == base) {
            Some(g) => {
                g.code.push_str("\n\n");
                g.code.push_str(&text);
            }
            None => groups.push(Group { kind: "other", name: label, line, code: text }),
        }
    }
    groups.sort_by_key(|g| g.line);
    groups.into_iter().map(|g| json!({ "kind": g.kind, "name": g.name, "line": g.line, "code": g.code })).collect()
}

/// The line where `item` starts, its doc comments and attributes included.
fn start_line(item: &Item) -> usize {
    item.to_token_stream().into_iter().next().map_or(1, |t| t.span().start().line)
}

/// The kind and name of what `item` defines, or `None` for an `impl` or a helper macro.
fn define(item: &Item) -> Option<(&'static str, String)> {
    Some(match item {
        Item::Struct(s) => {
            let name = s.ident.to_string();
            let union = |ty: &Type| matches!(ty, Type::Path(p) if p.path.segments.last().is_some_and(|l| l.ident == format!("{name}Variants")));
            let kind = match &s.fields {
                Fields::Unnamed(f) if f.unnamed.len() == 1 => {
                    if f.unnamed.first().is_some_and(|field| union(&field.ty)) { "union" } else { "newtype" }
                }
                Fields::Named(_) | Fields::Unnamed(_) | Fields::Unit => "struct",
            };
            (kind, name)
        }
        Item::Enum(e) if e.ident.to_string().ends_with("Variants") => return None,
        Item::Enum(e) => ("enum", e.ident.to_string()),
        Item::Type(t) => ("alias", t.ident.to_string()),
        Item::Mod(m) if m.ident == "tags" => ("tags", m.ident.to_string()),
        Item::Mod(m) => ("operation", m.ident.to_string()),
        Item::Trait(t) => ("trait", t.ident.to_string()),
        Item::Const(c) => ("const", c.ident.to_string()),
        Item::Static(s) => ("static", s.ident.to_string()),
        Item::Fn(f) => ("fn", f.sig.ident.to_string()),
        Item::Macro(m) if m.mac.path.segments.last().is_some_and(|l| l.ident == "object") => {
            ("struct", after_keyword(m.mac.tokens.clone())?.to_string())
        }
        Item::ExternCrate(_)
        | Item::ForeignMod(_)
        | Item::Impl(_)
        | Item::Macro(_)
        | Item::TraitAlias(_)
        | Item::Union(_)
        | Item::Use(_)
        | Item::Verbatim(_)
        | _ => return None,
    })
}

/// The type that an `impl`, an enum of union branches or a helper macro belongs to.
fn owner(item: &Item) -> Option<String> {
    match item {
        Item::Impl(i) => {
            let Type::Path(p) = &*i.self_ty else { return None };
            p.path.segments.last().map(|l| l.ident.to_string())
        }
        Item::Enum(e) => Some(e.ident.to_string()),
        Item::Macro(m) => m
            .mac
            .tokens
            .clone()
            .into_iter()
            .find_map(|t| if let TokenTree::Ident(i) = t { Some(i.to_string()) } else { None }),
        Item::Const(_)
        | Item::ExternCrate(_)
        | Item::Fn(_)
        | Item::ForeignMod(_)
        | Item::Mod(_)
        | Item::Static(_)
        | Item::Struct(_)
        | Item::Trait(_)
        | Item::TraitAlias(_)
        | Item::Type(_)
        | Item::Union(_)
        | Item::Use(_)
        | Item::Verbatim(_)
        | _ => None,
    }
}

/// A short name for an item that belongs to no type of this file: `impl Trait for Type`, `use …` or `macro!`.
fn label(item: &Item) -> String {
    let path = |p: &syn::Path| p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::");
    match item {
        Item::Impl(i) => {
            let ty =
                if let Type::Path(p) = &*i.self_ty { path(&p.path) } else { i.self_ty.to_token_stream().to_string() };
            match &i.trait_ {
                Some((t, _)) => format!("impl {} for {ty}", path(t)),
                None => format!("impl {ty}"),
            }
        }
        Item::Use(u) => format!("use {}", u.tree.to_token_stream()).replace(" :: ", "::").replace(" ,", ","),
        Item::Macro(m) => format!("{}!", path(&m.mac.path)),
        Item::Const(_)
        | Item::Enum(_)
        | Item::ExternCrate(_)
        | Item::Fn(_)
        | Item::ForeignMod(_)
        | Item::Mod(_)
        | Item::Static(_)
        | Item::Struct(_)
        | Item::Trait(_)
        | Item::TraitAlias(_)
        | Item::Type(_)
        | Item::Union(_)
        | Item::Verbatim(_)
        | _ => item.to_token_stream().into_iter().take(3).map(|t| t.to_string()).collect::<Vec<_>>().join(" "),
    }
}

/// The identifier after the first `struct` or `enum` in `tokens`.
fn after_keyword(tokens: TokenStream) -> Option<proc_macro2::Ident> {
    let mut seen = false;
    for t in tokens {
        if let TokenTree::Ident(i) = t {
            if seen {
                return Some(i);
            }
            seen = i == "struct" || i == "enum";
        }
    }
    None
}

#[cfg(test)]
#[expect(clippy::disallowed_methods, reason = "the tests read the shop's description and build the page's crate")]
mod tests {
    use super::{client_code, honig_features, main_code, server_code, space_items, with_description, with_runtime};

    #[test]
    fn the_server_state_holds_a_database_pool() {
        let code = server_code(
            &syn::parse_quote!(
                pub trait Api {}
            ),
            &[],
            &std::collections::BTreeSet::default(),
            "",
        );
        assert!(code.contains("api::Server::new(MyApi { db: Db })"), "{code}");
        assert!(code.contains("struct MyApi {\n    db: Db,\n}"), "{code}");
        assert!(
            code.contains(
                "let router = axum::Router::new().fallback_service(service);\n    axum::serve(listener, router).await"
            ),
            "{code}"
        );
    }

    /// A response that is no success reaches the caller as the `ClientError` of `into_result`.
    #[test]
    fn the_client_fails_with_the_client_error() {
        let operations = syn::parse_quote!(
            pub mod get_order {
                pub struct Params {}
                impl Params {
                    pub fn new() -> Self {
                        Self {}
                    }
                }
                pub enum Response {
                    Ok(Order),
                    NotFound,
                }
                impl Response {
                    pub fn into_result(self) -> Result<Order, ::honig::ClientError> {
                        todo!()
                    }
                }
            }
        );
        let code = client_code(&syn::parse_quote!(), &operations, &std::collections::BTreeSet::default(), "", false);
        assert!(code.contains("use crate::api;\n"), "{code}");
        assert!(code.contains("let success = client.get_order().await?.into_result()?;"), "{code}");
        assert!(!code.contains("Failure") && !code.contains("credential"), "{code}");
    }

    /// `!` is no `Into<i64>`: the placeholder of such an argument is cast to the type.
    #[test]
    fn a_placeholder_argument_has_the_type_of_its_into() {
        let operations = syn::parse_quote!(
            pub mod get_product {
                pub struct Params {
                    product_id: i64,
                    sku: types::Sku,
                }
                impl Params {
                    pub fn new(product_id: impl Into<i64>, sku: types::Sku) -> Self {
                        todo!()
                    }
                }
            }
        );
        let code = client_code(&syn::parse_quote!(), &operations, &std::collections::BTreeSet::default(), "", false);
        assert!(code.contains(r#"Params::new(todo!("product_id") as i64, todo!("sku"))"#), "{code}");
    }

    #[test]
    fn a_stub_keeps_the_names_of_its_arguments() {
        let code = server_code(
            &syn::parse_quote!(
                pub trait Api {
                    fn verify_bearer(
                        &self,
                        credential: &str,
                        request: &::honig::Request,
                    ) -> impl Future<Output = Result<Option<()>, ::honig::ApiError>> + Send;
                }
            ),
            &[],
            &std::collections::BTreeSet::default(),
            "",
        );
        assert!(code.contains("async fn verify_bearer(\n        &self,\n        credential: &str,"), "{code}");
    }

    /// `main.rs` serves with `server::serve` and calls with `client::call`.
    #[test]
    fn main_serves_or_calls() {
        let code = main_code(true, true);
        assert!(
            code.contains("server::serve(\"127.0.0.1:3000\")") && code.contains("client::call(\"127.0.0.1:3000\")"),
            "{code}"
        );
        assert!(include_str!("template/client.rs").contains("pub async fn call(addr: &str)"));
    }

    #[test]
    fn the_features_may_span_lines() {
        let settings = "[dependencies]\nhonig = { version = \"=1.2.3\", features = [\n    \"ureq\",\n] }\n";
        let features = honig_features(&[("Cargo.toml".to_owned(), settings.to_owned())]);
        assert_eq!(features, Some(vec!["ureq".to_owned()]));
    }

    /// A conflict between two merged descriptions points at the line of the second one.
    #[test]
    fn a_diagnostic_has_the_line_of_its_description() {
        let description = |ty: &str| {
            format!(
                "openapi: 3.2.0\ninfo:\n  title: Shop\n  version: '1'\npaths: {{}}\ncomponents:\n  schemas:\n    Price:\n      type: {ty}\n"
            )
        };
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"public.yaml\", \"billing.yaml\"]\n";
        let files = serde_json::json!({ "Cargo.toml": settings, "public.yaml": description("string"), "billing.yaml": description("integer") });
        let out: serde_json::Value = serde_json::from_str(&super::generate(&files.to_string())).unwrap();
        let diagnostic = &out["diagnostics"][0];
        assert_eq!(diagnostic["pointer"], "billing.yaml#/components/schemas/Price", "{out}");
        assert_eq!(diagnostic["line"], 8);
    }

    /// A path that the page searches for, such as `ops::get_product::HandlerRequest`, ends in one of these.
    #[test]
    fn a_file_lists_the_paths_it_defines() {
        let code = "pub mod get_product {\n    pub type Request<A> = ();\n}\nimpl Client {\n    pub fn get_product(&self) {}\n}\n";
        let file = super::file_json("operations.rs", code);
        let found: Vec<String> = file["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| format!("{} {}", d["path"].as_str().unwrap(), d["line"]))
            .collect();
        assert_eq!(found, ["get_product 1", "get_product::Request 2", "Client::get_product 5"]);
    }

    const SETTINGS: &str = "[dependencies]
honig = { features = [] }

[package.metadata.honig.api]
# Several descriptions merge into one API.
descriptions = [
    \"public.yaml\",
]
client = true
";

    /// A list over several lines, as you may write it, takes the new description and keeps its comment.
    #[test]
    fn a_description_joins_the_list_of_the_module() {
        let merged = with_description(SETTINGS, "billing.yaml", true).unwrap();
        assert!(merged.contains("# Several descriptions merge into one API.\n"), "{merged}");
        assert!(merged.contains("\"public.yaml\",") && merged.contains("\"billing.yaml\""), "{merged}");
        let alone = with_description(SETTINGS, "billing.yaml", false).unwrap();
        assert!(alone.contains("descriptions = [\"billing.yaml\"]"), "{alone}");
        assert!(with_description("[package]\n", "billing.yaml", true).is_err());
    }

    #[test]
    fn a_fresh_crate_gets_the_version_and_the_features() {
        let filled = with_runtime(SETTINGS, "1.2.3", &["axum", "reqwest"]).unwrap();
        assert!(filled.contains("honig = { version = \"=1.2.3\", features = [\"axum\", \"reqwest\"] }\n"), "{filled}");
        assert_eq!(with_runtime(&filled, "1.2.4", &[]), None);
    }

    #[test]
    fn a_blank_line_parts_the_items_of_an_impl() {
        let code = "fn serve() {
    let app = 1;
    run(app)
}
impl Api for MyApi {
    /// Types.
    type BasicAuth = ();
    type BearerAuth = ();
    /// Checks.
    async fn verify(&self) {
        todo!()
    }
    fn list(&self) {
        todo!()
    }
    async fn retrieve(
        &self,
        req: ops::retrieve::HandlerRequest,
    ) -> Result<ops::retrieve::Response, api::ApiError> {
        todo!()
    }
}
";
        let spaced = "fn serve() {
    let app = 1;
    run(app)
}
impl Api for MyApi {
    /// Types.
    type BasicAuth = ();
    type BearerAuth = ();

    /// Checks.
    async fn verify(&self) {
        todo!()
    }

    fn list(&self) {
        todo!()
    }

    async fn retrieve(
        &self,
        req: ops::retrieve::HandlerRequest,
    ) -> Result<ops::retrieve::Response, api::ApiError> {
        todo!()
    }
}
";
        assert_eq!(space_items(code), spaced);
    }

    /// An API of the shop, `internal` or `public`, generated from a crate fresh from an example.
    fn shop(api: &str) -> serde_json::Value {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let description = std::fs::read_to_string(root.join(format!("../../examples/shop/{api}.yaml"))).unwrap();
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]\nclient = true\nserver = true\n\n\
                        [dependencies]\nhonig = { features = [] }\n";
        let files = serde_json::json!({ "Cargo.toml": settings, "openapi.yaml": description }).to_string();
        serde_json::from_str(&super::generate(&files)).unwrap()
    }

    /// A fresh crate of the page asks for the Honig of the workspace, the version that generated code pins.
    #[test]
    fn the_page_gets_the_version_of_the_workspace() {
        let workspace = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).unwrap();
        let version = workspace.lines().find_map(|line| line.strip_prefix("version = ")).unwrap().trim_matches('"');
        let settings = shop("internal")["settings"].as_str().unwrap().to_owned();
        assert!(
            settings.contains(&format!("honig = {{ version = \"={version}\", features = [\"axum\", \"reqwest\", ")),
            "{settings}"
        );
    }

    /// The crate that the page builds for each API of the shop compiles: the module and the code around it. The
    /// example operation of the public API takes a parameter, the one of the internal API none.
    #[test]
    fn the_scaffold_of_the_shop_compiles() {
        for api in ["internal", "public"] {
            scaffold_compiles(api);
        }
    }

    fn scaffold_compiles(api: &str) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = shop(api);
        let dir = root.join("target").join(format!("scaffold-{api}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("src").join("api")).unwrap();
        for file in out["files"].as_array().unwrap() {
            let path = dir.join("src").join("api").join(file["name"].as_str().unwrap());
            std::fs::write(path, file["code"].as_str().unwrap()).unwrap();
        }
        for (name, code) in out["yours"].as_object().unwrap() {
            std::fs::write(dir.join("src").join(name), code.as_str().unwrap()).unwrap();
        }
        let settings = ("Cargo.toml".to_owned(), out["settings"].as_str().unwrap().to_owned());
        let features: Vec<String> = honig_features(&[settings]).unwrap().iter().map(|f| format!("{f:?}")).collect();
        let honig = root.join("../../honig").canonicalize().unwrap();
        let manifest = format!(
            "[package]\nname = \"scaffold\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n\
             honig = {{ path = {:?}, features = [{}] }}\n\
             axum = {{ version = \"0.8\", default-features = false, features = [\"http1\", \"tokio\"] }}\n\
             serde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n\
             tokio = {{ version = \"1\", features = [\"macros\", \"net\", \"rt-multi-thread\", \"signal\"] }}\n",
            honig.display().to_string(),
            features.join(", ")
        );
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        let check = std::process::Command::new(env!("CARGO"))
            .args(["check", "--quiet", "--manifest-path"])
            .arg(dir.join("Cargo.toml"))
            .env("CARGO_TARGET_DIR", root.join("target").join("scaffold-target"))
            .output()
            .unwrap();
        assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));
    }

    /// The tabs of the page list each item of the shop's internal API under its kind, and each impl of a type or an
    /// operation joins it.
    #[test]
    fn the_items_of_the_shop_have_their_kinds() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let description = std::fs::read_to_string(root.join("../../examples/shop/internal.yaml")).unwrap();
        let settings = "[package.metadata.honig.api]\ndescriptions = [\"openapi.yaml\"]\n";
        let files = serde_json::json!({ "Cargo.toml": settings, "openapi.yaml": description }).to_string();
        let out: serde_json::Value = serde_json::from_str(&super::generate(&files)).unwrap();
        let mut found = std::collections::BTreeSet::new();
        for file in out["files"].as_array().unwrap() {
            for item in file["items"].as_array().unwrap() {
                found.insert(format!("{} {} {}", file["name"].as_str().unwrap(), item["kind"], item["name"]));
            }
        }
        for want in [
            r#"operations.rs "operation" "get_product""#,
            r#"types.rs "enum" "Product""#,
            r#"types.rs "struct" "Jar""#,
            r#"types.rs "enum" "ProductEventEvent""#,
            r#"server.rs "trait" "Api""#,
        ] {
            assert!(found.contains(want), "no {want} in {found:#?}");
        }
        let model = |f: &&String| f.starts_with("types.rs ") || f.starts_with("operations.rs ");
        let other: Vec<&String> =
            found.iter().filter(model).filter(|f| f.contains(r#" "other" "#) && !f.contains(r#" "use "#)).collect();
        assert_eq!(
            other,
            Vec::<&String>::new(),
            "items of the model, other than imports, that join no type or operation"
        );
    }
}
