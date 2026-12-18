//! End-to-end generation: spec file to formatted module files on disk.

use std::path::{Path, PathBuf};

use crate::diag::Diagnostics;
use crate::emit::Options;
use crate::emit::rust::{self, needs};
use crate::json::Pointer;

/// The result of generating a module.
#[derive(Debug)]
#[non_exhaustive]
pub struct Generated {
    /// Files to write as (path relative to the module directory, contents).
    pub files: Vec<(String, String)>,
    /// The types and the operations of the files, in the order of each file.
    pub items: Vec<rust::Item>,
    /// Every diagnostic from loading and building.
    pub diagnostics: Diagnostics,
    /// Number of generated operations.
    pub operations: usize,
    /// Number of generated named types.
    pub types: usize,
    /// Runtime features the description needs whatever the crate depends on: the codecs it calls.
    pub runtime_features: Vec<&'static str>,
    /// The crates besides Honig that the files refer to: `serde`, and `serde_json` when they use it.
    pub crates: Vec<&'static str>,
    /// The method of each operation as your `impl` of the server trait writes it.
    pub(crate) handlers: Vec<rust::Handler>,
    /// The code around the module that the playground writes as yours.
    #[cfg(feature = "scaffold")]
    pub scaffold: rust::Scaffold,
}

/// Loads, validates, builds the IR and emits formatted files.
///
/// Fails when the document cannot be parsed or has any error: code from it would differ from what it says. Warnings
/// are reported beside the files.
pub fn generate(spec: &Path, opts: &Options) -> Result<Generated, Diagnostics> {
    generate_all(&[spec.to_path_buf()], opts)
}

/// Returns [`generate`] from several root documents merged into one: their paths, webhooks, components and tags.
///
/// # Errors
/// As [`generate`]. Also when two files describe the same operation or give one component name two values.
pub fn generate_all(specs: &[PathBuf], opts: &Options) -> Result<Generated, Diagnostics> {
    let loaded = load(specs, opts)?;
    let built = ir(&loaded, opts);
    let trees = emit(&built, opts);
    print(&loaded, built, trees, opts)
}

impl Generated {
    /// Returns the method of each operation as your `impl` of its server trait writes it: (trait, method with a
    /// `todo!()` body).
    pub fn handlers(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.handlers.iter().map(|h| (h.server_trait, h.code.as_str()))
    }
}

/// A description loaded, bundled and checked: what [`ir()`] builds from.
///
/// [`generate_all`] runs the phases in turn: [`load()`], [`ir()`], [`emit()`] and [`print()`]. The scaling bench
/// measures each alone.
#[derive(Debug)]
pub struct Loaded {
    doc: crate::json::Doc,
    diagnostics: Diagnostics,
    from_v20: bool,
    messaging: crate::asyncapi::Messaging,
}

/// The types and operations of a description: what [`emit()`] turns into syntax trees.
#[derive(Debug)]
pub struct Ir {
    api: crate::ir::Api,
    diagnostics: Diagnostics,
}

/// The files of a module as syntax trees: what [`print()`] writes as Rust source.
#[derive(Debug)]
pub struct Trees(rust::Trees);

/// Loads `specs` merged into one description, bundles their references and checks what generated code cannot represent.
///
/// # Errors
/// As [`generate_all`].
pub fn load(specs: &[PathBuf], opts: &Options) -> Result<Loaded, Diagnostics> {
    checked(&crate::load::load_paths_with(specs, &opts.overlays, &crate::disk::read))
}

/// Returns [`generate_all`] with every file, the descriptions, their overlays and external refs, read by `read`.
///
/// # Errors
/// As [`generate_all`].
pub(crate) fn generate_from(
    specs: &[PathBuf],
    opts: &Options,
    read: crate::resolve::Read<'_>,
) -> Result<Generated, Diagnostics> {
    let loaded = checked(&crate::load::load_paths_with(specs, &opts.overlays, read))?;
    let built = ir(&loaded, opts);
    let trees = emit(&built, opts);
    print(&loaded, built, trees, opts)
}

/// Returns `loaded` once it has a model and no error.
fn checked(loaded: &crate::load::Loaded) -> Result<Loaded, Diagnostics> {
    let mut diagnostics = loaded.diagnostics.clone();
    if loaded.model.is_none() {
        return Err(diagnostics);
    }
    let Some(doc) = loaded.doc() else { return Err(diagnostics) };
    // A requirement on a scheme the generator cannot see cannot be checked: code from it would skip it.
    for (ptr, key) in crate::resolve::security::unresolved_security(&doc) {
        diagnostics.error(ptr, format!("security scheme `{key}` does not resolve: generated code would skip it"));
    }
    for ptr in crate::resolve::security::security_not_lists(&doc) {
        diagnostics.error(
            ptr,
            "`security` must be a list: write `[]` for a public operation or remove the key to use the root's",
        );
    }
    // Code from a description with an error would differ from what it says.
    if diagnostics.refused() {
        return Err(diagnostics);
    }
    let from_v20 = loaded.source == Some(crate::version::Version::V20);
    Ok(Loaded { doc, diagnostics, from_v20, messaging: loaded.messaging.clone() })
}

/// Builds the types and operations of `loaded`.
pub fn ir(loaded: &Loaded, opts: &Options) -> Ir {
    let mut diagnostics = Diagnostics::default();
    let mut api = build_ir(&loaded.doc, loaded.from_v20, opts, &mut diagnostics);
    api.messaging = loaded.messaging.clone();
    Ir { api, diagnostics }
}

/// Builds the types and operations of `doc` with the settings of `opts`. `from_v20`: the description was Swagger 2.0.
pub(crate) fn build_ir(
    doc: &crate::json::Doc,
    from_v20: bool,
    opts: &Options,
    diagnostics: &mut Diagnostics,
) -> crate::ir::Api {
    let build = crate::ir::BuildOptions {
        keep_unknown: opts.keep_unknown,
        from_v20,
        lenient: opts.client.is_some_and(|c| c.allow_unknown_values),
        reserved: rust::names::RESERVED,
        crates: &opts.rust.crates,
    };
    crate::ir::build_with(doc, diagnostics, &build)
}

/// Returns the files of the module of `built` as syntax trees.
pub fn emit(built: &Ir, opts: &Options) -> Trees {
    Trees(rust::trees(&built.api, opts))
}

/// Prints `trees` as the files of the module, with what [`generate_all`] reports beside them.
///
/// # Errors
/// The trees do not form Rust files: a bug of the generator, reported as an error.
pub fn print(loaded: &Loaded, built: Ir, trees: Trees, opts: &Options) -> Result<Generated, Diagnostics> {
    let mut diagnostics = loaded.diagnostics.clone();
    diagnostics.0.extend(built.diagnostics.0);
    let api = &built.api;
    for (at, message) in rust::asyncapi::ws::ungenerated(api) {
        diagnostics.warning(at, message);
    }
    for name in rust::unknown_operations(api, opts) {
        diagnostics.error(
            Pointer::root(),
            format!("`{name}` is not an operation of the description: check `ids` in `operations`"),
        );
    }
    for tag in rust::unknown_tags(api, opts) {
        diagnostics
            .error(Pointer::root(), format!("`{tag}` is the first tag of no operation: check `tags` in `operations`"));
    }
    for key in rust::unknown_derives(api, opts) {
        diagnostics
            .error(Pointer::root(), format!("`derives` names `{key}`, which is no generated type: check the name"));
    }
    for key in rust::underivable(api, opts) {
        diagnostics.warning(
            Pointer::root(),
            format!(
                "`derives` names `{key}`, an alias or a checked type, which takes no derive. Remove `{key}` from \
                 `derives`"
            ),
        );
    }
    if diagnostics.refused() {
        return Err(diagnostics);
    }
    #[cfg(feature = "scaffold")]
    let scaffold = trees.0.scaffold.clone();
    let crates = trees.0.crates.clone();
    let (files, items) = match rust::print(trees.0) {
        Ok(printed) => printed,
        Err(e) => {
            diagnostics.error(Pointer::root(), format!("{e} (a Honig bug: please report it)"));
            return Err(diagnostics);
        }
    };
    let handlers = match rust::handlers(api, opts) {
        Ok(handlers) => handlers,
        Err(e) => {
            diagnostics.error(Pointer::root(), format!("{e} (a Honig bug: please report it)"));
            return Err(diagnostics);
        }
    };
    diagnostics.0.extend(rust::warnings(api, opts));
    if let Some(kept) = rust::kept_pointers(&loaded.doc.root, api, opts) {
        let reached = |p: &Pointer| kept.iter().any(|k| p.starts_with(k));
        let filtered =
            |p: &Pointer| ["/paths/", "/webhooks/", "/components/"].iter().any(|s| p.as_str().starts_with(s));
        diagnostics.0.retain(|d| d.level == crate::diag::Level::Error || !filtered(&d.pointer) || reached(&d.pointer));
    }
    diagnostics.0.extend(rust::untagged(api, opts));
    loaded.messaging.locate(&mut diagnostics);
    let (operations, types) = rust::counts(api, opts);
    Ok(Generated {
        handlers,
        #[cfg(feature = "scaffold")]
        scaffold,
        runtime_features: needs::runtime_features(
            api,
            &opts.rust.libs,
            opts.client.is_some(),
            opts.server.is_some(),
            needs::Uses {
                patterns: needs::uses_pattern(&loaded.doc.root),
                mail_formats: needs::uses_format(&loaded.doc.root, &["email", "idn-email", "hostname", "idn-hostname"]),
            },
        ),
        crates,
        files,
        items: located(&loaded.messaging, items),
        diagnostics,
        operations,
        types,
    })
}

/// Returns `items` with each pointer into the `OpenAPI` 3.2 form of a description moved to where it is written. An
/// item that an overlay added has none: it is not written in a description.
fn located(messaging: &crate::asyncapi::Messaging, mut items: Vec<rust::Item>) -> Vec<rust::Item> {
    for item in &mut items {
        let written = item.pointer.take().map(|p| messaging.written(&p, None));
        #[cfg(feature = "overlays")]
        let written = written.filter(|(_, file)| !messaging.is_overlay(file.as_deref()));
        item.pointer = written.map(|(p, _)| p);
    }
    items
}

/// Returns the canonical form for comparing a file on disk with fresh output. So the `cargo fmt` of the user over
/// generated files does not make them stale. It is printed by `prettyplease` and keeps a leading `// @generated` line
/// (syn drops plain comments). Text that does not parse stays as it is.
fn canonical(code: &str) -> String {
    let (header, body) = match code.split_once('\n') {
        Some((first, rest)) if first.starts_with("// @generated") => (format!("{first}\n"), rest),
        _ => (String::new(), code),
    };
    // The one place a string becomes a syntax tree: normalizing a file already
    // on disk for the stale check (and the bridge for user-edited files).
    #[expect(clippy::disallowed_methods, reason = "loads existing files back; generation itself builds trees")]
    let Ok(file) = syn::parse_file(body) else { return code.to_owned() };
    format!("{header}{}", rust::macro_text::unparse(file))
}

/// Whether the file on disk contains the fresh `code`. Git on Windows can check it out with CRLF line endings.
fn same(existing: &str, code: &str) -> bool {
    let existing = existing.replace("\r\n", "\n");
    existing == code || canonical(&existing) == canonical(code)
}

/// Returns the files of the module that differ from `files` (missing or changed), the root at `root`, and a root
/// left in the other place (extra).
pub(crate) fn stale(dir: &Path, root: &Path, files: &[(String, String)]) -> Vec<String> {
    let mut out = vec![];
    for (name, code) in files {
        match crate::disk::read(&crate::disk::placed(dir, root, name)) {
            Ok(existing) if same(&existing, code) => {}
            Ok(_) => out.push(format!("{name} (changed)")),
            Err(_) => out.push(format!("{name} (missing)")),
        }
    }
    let inside = dir.join(crate::disk::ROOT_FILE);
    let other = if root == inside { dir.with_extension("rs") } else { inside };
    if crate::disk::is_generated(&other) {
        out.push(format!("{} (extra)", other.display()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{same, stale};
    use crate::disk::{is_file, write_module};

    /// A file that `cargo fmt` reformatted is up to date. Only a leading `// @generated` line is compared as text.
    #[test]
    fn a_reformatted_file_is_up_to_date_and_a_new_header_is_not() {
        assert!(same("pub struct A;\npub struct B {}\n", "pub struct A;\npub struct B {\n}\n"));
        assert!(same("pub  struct A;\n", "pub struct A;\n"));
        assert!(!same("// @generated by honig 1\npub struct A;\n", "// @generated by honig 2\npub struct A;\n"));
    }

    /// The handlers of a server name its trait, and a selection keeps the warnings of what it keeps and of what is
    /// outside `paths`, `webhooks` and `components`.
    #[test]
    fn a_generated_server_lists_its_handlers_and_a_selection_its_warnings() {
        let doc = serde_json::json!({"openapi": "3.2.0", "info": {"title": "Shop", "version": "1"},
            "jsonSchemaDialect": "https://shop.example.com/dialect",
            "paths": {"/orders": {"get": {"operationId": "listOrders", "responses": {"200": {"description": "Ok.",
                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Size"}}}}}}}},
            "components": {"schemas": {"Size": {"type": "integer", "enum": [1, 2], "x-enum-varnames": ["Small", "Large"]}}}});
        let opts = crate::emit::Options {
            operations: Some(crate::settings::Selection { ids: vec!["listOrders".to_owned()], tags: vec![] }),
            ..crate::emit::Options::default()
        };
        let text = doc.to_string();
        let path = std::path::PathBuf::from("shop.json");
        let made = super::generate_from(&[path], &opts, &|_| Ok(text.clone())).unwrap_or_else(|d| panic!("{:?}", d.0));
        let handlers: Vec<(&str, &str)> = made.handlers().collect();
        assert!(matches!(handlers.as_slice(), [("Api", code)] if code.contains("fn list_orders")), "{handlers:?}");
        let warned = made.diagnostics.iter().any(|d| d.pointer.as_str().starts_with("/components/schemas/Size"));
        assert!(warned, "{:?}", made.diagnostics);
        assert!(made.diagnostics.iter().any(|d| d.pointer.as_str() == "/jsonSchemaDialect"), "{:?}", made.diagnostics);
    }

    /// A warning inside a payload that Honig moved under `components/schemas` points at the payload in the message.
    #[test]
    fn a_warning_in_a_moved_payload_points_at_its_message() {
        let doc = serde_json::json!({"asyncapi": "3.1.0", "info": {"title": "Live", "version": "1"},
            "servers": {"shop": {"host": "shop.example.com", "protocol": "wss"}},
            "channels": {"stock": {"address": "/stock", "messages": {"level": {"$ref": "#/components/messages/Level"}}}},
            "operations": {"onLevel": {"action": "send", "channel": {"$ref": "#/channels/stock"}}},
            "components": {"messages": {"Level": {"payload":
                {"type": "integer", "enum": [1, 2], "x-enum-varnames": ["Low", "High"]}}}}});
        let text = doc.to_string();
        let path = std::path::PathBuf::from("live.json");
        let opts = crate::emit::Options::default();
        let made = super::generate_from(&[path], &opts, &|_| Ok(text.clone())).unwrap_or_else(|d| panic!("{:?}", d.0));
        let pointers: Vec<&str> = made.diagnostics.iter().map(|d| d.pointer.as_str()).collect();
        assert!(pointers.contains(&"/components/messages/Level/payload/x-enum-varnames"), "{pointers:?}");
        assert!(!pointers.iter().any(|p| p.starts_with("/components/schemas/")), "{pointers:?}");
    }

    /// Only a channel that no WebSocket or HTTP server carries warns that Honig generates nothing for it.
    #[test]
    fn only_a_channel_on_another_protocol_warns() {
        let doc = serde_json::json!({"asyncapi": "3.1.0", "info": {"title": "Stock", "version": "1"},
            "servers": {"live": {"host": "shop.example.com", "protocol": "wss"},
                "hooks": {"host": "shop.example.com", "protocol": "https"},
                "queue": {"host": "queue.example.com", "protocol": "kafka"}},
            "channels": {
                "stock": {"address": "/stock", "servers": [{"$ref": "#/servers/live"}]},
                "restock": {"address": "/restock", "servers": [{"$ref": "#/servers/hooks"}]},
                "audit": {"address": "audit", "servers": [{"$ref": "#/servers/queue"}]}}});
        let text = doc.to_string();
        let path = std::path::PathBuf::from("stock.json");
        let opts = crate::emit::Options::default();
        let made = super::generate_from(&[path], &opts, &|_| Ok(text.clone())).unwrap_or_else(|d| panic!("{:?}", d.0));
        let warned: Vec<&str> = made
            .diagnostics
            .iter()
            .filter(|d| d.message.contains("Honig generates"))
            .map(|d| d.pointer.as_str())
            .collect();
        assert_eq!(warned, ["/channels/audit"], "{:?}", made.diagnostics);
    }

    /// A message that the server receives gets a method on `Api` beside the handshake method of its channel: an operation
    /// named like the handshake method gets a number, and a warning at its message.
    #[test]
    fn a_receive_method_named_like_another_method_of_api_is_numbered() {
        let doc = serde_json::json!({"asyncapi": "3.1.0", "info": {"title": "Stock", "version": "1"},
            "servers": {"shop": {"host": "shop.example.com", "protocol": "wss"}},
            "channels": {"stock": {"address": "/stock", "messages": {"watch": {"$ref": "#/components/messages/Watch"}}}},
            "operations": {"stockSocket": {"action": "receive", "channel": {"$ref": "#/channels/stock"}}},
            "components": {"messages": {"Watch": {"payload": {"type": "object"}}}}});
        let text = doc.to_string();
        let path = std::path::PathBuf::from("stock.json");
        let opts = crate::emit::Options::default();
        let made = super::generate_from(&[path], &opts, &|_| Ok(text.clone())).unwrap_or_else(|d| panic!("{:?}", d.0));
        let numbered = made.diagnostics.iter().find(|d| d.message.contains("`stock_socket2`"));
        let pointer = numbered.map(|d| d.pointer.as_str());
        assert_eq!(pointer, Some("/components/messages/Watch"), "{:?}", made.diagnostics);
    }

    /// Generates a 2.6 document whose `subscribe` message has headers, which WebSocket messages leave out, and an
    /// enum payload.
    fn upgraded_stock() -> super::Generated {
        let doc = serde_json::json!({"asyncapi": "2.6.0", "info": {"title": "Stock", "version": "1"},
            "servers": {"shop": {"url": "shop.example.com", "protocol": "wss"}},
            "channels": {"stock": {"subscribe": {"operationId": "sendLevel", "message": {
                "headers": {"type": "object"},
                "payload": {"type": "integer", "enum": [1, 2], "x-enum-varnames": ["Low", "High"]}}}}}});
        let text = doc.to_string();
        let path = std::path::PathBuf::from("stock.json");
        let opts = crate::emit::Options::default();
        super::generate_from(&[path], &opts, &|_| Ok(text.clone())).unwrap_or_else(|d| panic!("{:?}", d.0))
    }

    /// A warning about an upgraded 2.x document points where the document is written, not into the 3.0 document that
    /// Honig reads: at the `subscribe` message and a payload under it.
    #[test]
    fn a_warning_in_an_upgraded_document_points_where_it_is_written() {
        let made = upgraded_stock();
        let pointers: Vec<&str> = made.diagnostics.iter().map(|d| d.pointer.as_str()).collect();
        assert!(pointers.contains(&"/channels/stock/subscribe/message/headers"), "{pointers:?}");
        assert!(pointers.contains(&"/channels/stock/subscribe/message/payload/x-enum-varnames"), "{pointers:?}");
    }

    /// A generated item of an upgraded 2.x document points where the document is written: the type of the payload at
    /// the payload under `subscribe`.
    #[test]
    fn an_item_of_an_upgraded_document_points_where_it_is_written() {
        let made = upgraded_stock();
        let pointers: Vec<&str> =
            made.items.iter().filter_map(|i| i.pointer.as_ref()).map(super::Pointer::as_str).collect();
        assert!(pointers.contains(&"/channels/stock/subscribe/message/payload"), "{pointers:?}");
    }

    /// Generates a Swagger 2.0 document whose `Order` has two unwrapped XML arrays of one item name, and whose
    /// operation has a body and then a query parameter of an unknown `collectionFormat`.
    fn upgraded_orders() -> super::Generated {
        let doc = serde_json::json!({"swagger": "2.0", "info": {"title": "Shop", "version": "1"},
            "paths": {"/orders": {"post": {"operationId": "addOrder",
                "parameters": [{"in": "body", "name": "order", "schema": {"$ref": "#/definitions/Order"}},
                    {"in": "query", "name": "tags", "type": "array", "items": {"type": "string"},
                        "collectionFormat": "semicolons"}],
                "responses": {"204": {"description": "Added."}}}}},
            "definitions": {"Order": {"type": "object", "properties": {
                "lines": {"type": "array", "xml": {"wrapped": false}, "items": {"type": "string", "xml": {"name": "line"}}},
                "extras": {"type": "array", "xml": {"wrapped": false}, "items": {"type": "string", "xml": {"name": "line"}}}}}}});
        let text = doc.to_string();
        let path = std::path::PathBuf::from("orders.json");
        let opts = crate::emit::Options::default();
        super::generate_from(&[path], &opts, &|_| Ok(text.clone())).unwrap_or_else(|d| panic!("{:?}", d.0))
    }

    /// A warning about a Swagger 2.0 document points where the document is written, not into its 3.0 upgrade: at
    /// `definitions`, and at the parameter by its place among all parameters, the body included.
    #[test]
    fn a_warning_in_a_swagger_document_points_where_it_is_written() {
        let made = upgraded_orders();
        let pointers: Vec<&str> = made.diagnostics.iter().map(|d| d.pointer.as_str()).collect();
        assert!(pointers.contains(&"/definitions/Order"), "{pointers:?}");
        assert!(pointers.contains(&"/paths/~1orders/post/parameters/1/collectionFormat"), "{pointers:?}");
    }

    /// A generated item of a Swagger 2.0 document points where the document is written: `Order` at `definitions`.
    #[test]
    fn an_item_of_a_swagger_document_points_where_it_is_written() {
        let made = upgraded_orders();
        let pointers: Vec<&str> =
            made.items.iter().filter_map(|i| i.pointer.as_ref()).map(super::Pointer::as_str).collect();
        assert!(pointers.contains(&"/definitions/Order"), "{pointers:?}");
        assert!(!pointers.iter().any(|p| p.starts_with("/components/")), "{pointers:?}");
    }

    /// A warning inside a draft 7 tuple of a 3.1 description points where the description writes the tuple, at
    /// `items`, not at the `prefixItems` of its 2020-12 form.
    #[test]
    fn a_warning_in_a_reshaped_schema_points_where_it_is_written() {
        let doc = serde_json::json!({"openapi": "3.1.0", "info": {"title": "Shop", "version": "1"},
            "jsonSchemaDialect": "http://json-schema.org/draft-07/schema#",
            "paths": {"/orders": {"get": {"operationId": "listOrders", "responses": {"200": {"description": "The orders.",
                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Line"}}}}}}}},
            "components": {"schemas": {"Line": {"type": "array",
                "items": [{"type": "string", "nullable": true}, {"type": "integer"}]}}}});
        let text = doc.to_string();
        let opts = crate::emit::Options::default();
        let made = super::generate_from(&["orders.json".into()], &opts, &|_| Ok(text.clone()))
            .unwrap_or_else(|d| panic!("{:?}", d.0));
        let pointers: Vec<&str> = made.diagnostics.iter().map(|d| d.pointer.as_str()).collect();
        assert!(pointers.contains(&"/components/schemas/Line/items/0/nullable"), "{pointers:?}");
    }

    /// Generates a 3.1 document whose second query parameter allows `nullable`, with an overlay that removes the
    /// first one, adds a `nullable` property to `Order` and adds a `Receipt` schema.
    #[cfg(feature = "overlays")]
    fn overlaid_orders() -> super::Generated {
        let nullable = serde_json::json!({"type": "integer", "nullable": true});
        let doc = serde_json::json!({"openapi": "3.1.0", "info": {"title": "Shop", "version": "1"},
            "paths": {"/orders": {"get": {"operationId": "listOrders",
                "parameters": [{"in": "query", "name": "page", "schema": {"type": "integer"}},
                    {"in": "query", "name": "size", "schema": nullable}],
                "responses": {"200": {"description": "The orders.",
                    "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}}}}}},
            "components": {"schemas": {"Order": {"type": "object", "properties": {"id": {"type": "string"}}}}}});
        let overlay = serde_json::json!({"overlay": "1.1.0", "info": {"title": "Receipts", "version": "1"},
            "actions": [{"target": "$.paths['/orders'].get.parameters[0]", "remove": true},
                {"target": "$.components.schemas.Order.properties", "update": {"note": {"type": "string", "nullable": true}}},
                {"target": "$.components.schemas", "update": {"Receipt": {"type": "object",
                    "properties": {"total": {"type": "integer"}}}}}]});
        let opts = crate::emit::Options { overlays: vec!["receipts.json".into()], ..crate::emit::Options::default() };
        let read = |p: &std::path::Path| Ok(if p.ends_with("receipts.json") { &overlay } else { &doc }.to_string());
        super::generate_from(&["orders.json".into()], &opts, &read).unwrap_or_else(|d| panic!("{:?}", d.0))
    }

    /// A warning inside what an overlay added points into the overlay, and one after an array item that it removed
    /// points where the item is written.
    #[cfg(feature = "overlays")]
    #[test]
    fn a_warning_in_an_overlaid_document_points_where_it_is_written() {
        let made = overlaid_orders();
        let places: Vec<(&str, Option<&str>)> =
            made.diagnostics.iter().map(|d| (d.pointer.as_str(), d.file.as_deref())).collect();
        assert!(places.contains(&("/actions/1/update/note/nullable", Some("receipts.json"))), "{places:?}");
        assert!(places.contains(&("/paths/~1orders/get/parameters/1/schema/nullable", None)), "{places:?}");
    }

    /// A generated item that an overlay added has no pointer: no description has it.
    #[cfg(feature = "overlays")]
    #[test]
    fn an_item_that_an_overlay_added_has_no_pointer() {
        let made = overlaid_orders();
        let receipt = made.items.iter().find(|i| i.name == "Receipt").expect("Receipt is generated");
        assert_eq!(receipt.pointer, None);
        let order = made.items.iter().find(|i| i.name == "Order").expect("Order is generated");
        assert_eq!(order.pointer.as_ref().map(super::Pointer::as_str), Some("/components/schemas/Order"));
    }

    #[test]
    fn a_file_with_crlf_line_endings_is_not_stale() {
        let code = "// @generated by honig\npub struct A;\n";
        assert!(same(&code.replace('\n', "\r\n"), code));
        assert!(!same("// @generated by honig\r\npub struct B;\r\n", code));
    }

    #[test]
    fn the_root_of_a_module_moves_between_mod_rs_and_a_file_beside_it() {
        let src = std::env::temp_dir().join(format!("honig-module-root-{}", std::process::id())).join("src");
        let dir = src.join("api");
        let (inside, beside) = (dir.join("mod.rs"), src.join("api.rs"));
        let files = vec![
            ("mod.rs".to_owned(), "// @generated by honig\npub mod types;\n".to_owned()),
            ("types.rs".to_owned(), "// @generated by honig\npub struct A;\n".to_owned()),
        ];
        write_module(&dir, &beside, &files).unwrap();
        assert!(is_file(&beside) && is_file(&dir.join("types.rs")) && !is_file(&inside));
        assert_eq!(stale(&dir, &beside, &files), Vec::<String>::new());
        // Back to `mod.rs`: the root beside the directory is the one of an earlier run, so it goes.
        assert_eq!(
            stale(&dir, &inside, &files),
            ["mod.rs (missing)".to_owned(), format!("{} (extra)", beside.display())]
        );
        write_module(&dir, &inside, &files).unwrap();
        assert!(is_file(&inside) && !is_file(&beside));
        assert_eq!(stale(&dir, &inside, &files), Vec::<String>::new());
        // And again: the `mod.rs` in the directory goes.
        write_module(&dir, &beside, &files).unwrap();
        assert!(is_file(&beside) && !is_file(&inside));
    }
}
