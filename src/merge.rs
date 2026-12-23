//! Several root documents as one, each a complete document with its own paths and servers. Each file is bundled against
//! its own directory and upgraded to 3.2 alone. Then paths, webhooks, components and tags merge.
//!
//! What a file says for all of its operations stays with them. Files whose one server differs only in its path
//! (`/client/v3`, `/media/v1`) share the host: each file's base path moves into its path keys and the root server keeps
//! the host. So the client's base URL serves every operation. Root `servers` that differ otherwise move onto the file's
//! path items (3.2 section 4.9: a path item's `servers` override the root's). Root `security` that differs moves onto
//! the file's operations that have none of their own. The same path and method in two files and two different
//! components under one name are errors: the API has one of each, and the description decides which.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::diag::{Diagnostic, Diagnostics};
use crate::json::{Doc, Fields, Keyword, Member, Pointer, join};
use crate::{json, resolve, upgrade};

/// The HTTP methods of a path item (3.2 section 4.9).
use crate::spec::METHODS;

/// Returns the files of `specs` merged into one 3.2 document, the WebSocket channels of the AsyncAPI ones and the file
/// of each socket. `None` when a file does not load.
pub(crate) fn merge<'a>(
    specs: &'a [PathBuf],
    read: resolve::Read<'_>,
    diags: &mut Diagnostics,
) -> Option<(Value, crate::asyncapi::Messaging, Vec<&'a PathBuf>)> {
    let mut docs = vec![];
    let mut messaging = crate::asyncapi::Messaging::default();
    let mut socket_files = vec![];
    let mut asyncapi = vec![];
    for path in specs {
        let mut own = Diagnostics::default();
        let doc = one(path, specs, read, &mut own, &mut messaging);
        diags.extend(own.in_file(&path.display().to_string()));
        socket_files.resize(messaging.model.sockets.len(), path);
        let (doc, is_asyncapi) = doc?;
        asyncapi.push(is_asyncapi);
        docs.push((path, doc));
    }
    // The servers and security of an AsyncAPI file apply to its channels alone: its document has paths of none.
    let openapi: Vec<&Value> = docs.iter().zip(&asyncapi).filter(|(_, a)| !**a).map(|((_, d), _)| d).collect();
    let shared =
        |key: Member| openapi.windows(2).all(|w| w.first().map(|d| d.keyword(key)) == w.get(1).map(|d| d.keyword(key)));
    let (servers_shared, security_shared) = (shared(Member::Servers), shared(Member::Security));
    let split: Vec<Option<(String, String)>> = docs.iter().map(|(_, d)| one_server(d)).collect();
    let host = openapi.first().and_then(|d| one_server(d)).map(|(h, _)| h);
    let fold = !servers_shared
        && host.is_some()
        && openapi.iter().all(|d| one_server(d).map(|(h, _)| h).as_ref() == host.as_ref());
    let mut out = Map::new();
    if let (true, Some(host)) = (fold, &host) {
        out.insert(Member::Servers.as_str().to_owned(), serde_json::json!([{Member::Url.as_str(): host}]));
    }
    for ((path, doc), split) in docs.into_iter().zip(split) {
        let Value::Object(mut doc) = doc else { continue };
        let mut own = Diagnostics::default();
        if fold {
            doc.remove(Member::Servers.as_str());
            let base = split.map_or_else(String::new, |(_, b)| b);
            if let Some(Value::Object(paths)) = doc.get_mut(Member::Paths.as_str()) {
                *paths = std::mem::take(paths).into_iter().map(|(p, item)| (format!("{base}{p}"), item)).collect();
            }
        } else if !servers_shared && let Some(servers) = doc.remove(Member::Servers.as_str()) {
            each_item(&mut doc, |item| {
                item.entry(Member::Servers.as_str()).or_insert_with(|| servers.clone());
            });
        }
        if !security_shared && let Some(security) = doc.remove(Member::Security.as_str()) {
            let mut whole = Doc::new(Value::Object(doc));
            for operation in resolve::security::operations(&whole) {
                if let Some(Value::Object(operation)) = whole.root.pointer_mut(operation.as_str()) {
                    operation.entry(Member::Security.as_str()).or_insert_with(|| security.clone());
                }
            }
            let Value::Object(with_security) = whole.root else { continue };
            doc = with_security;
        }
        for (key, value) in doc {
            match (Member::of(&key), out.get_mut(&key)) {
                (_, None) => {
                    out.insert(key, value);
                }
                (Some(Member::Paths | Member::Webhooks), Some(Value::Object(into))) => {
                    items(into, value, &key, &mut own);
                }
                (Some(Member::Components), Some(Value::Object(into))) => components(into, value, &mut own),
                (Some(Member::Tags), Some(Value::Array(into))) => {
                    for tag in value.as_array().into_iter().flatten() {
                        if !into.iter().any(|t| t.keyword(Member::Name) == tag.keyword(Member::Name)) {
                            into.push(tag.clone());
                        }
                    }
                }
                // Two files that differ in the dialect of their schemas or in the identity of the description would
                // be read as the first's: a schema written for the other would mean something else.
                (Some(Member::JsonSchemaDialect | Member::SelfUri), Some(first)) if *first != value => {
                    own.error(
                        join(&Pointer::root(), &key),
                        format!("`{key}` is `{value}` here and `{first}` in an earlier file: merged files share one"),
                    );
                }
                // `openapi`, `info` and the rest: the first file's.
                _ => {}
            }
        }
        diags.extend(own.in_file(&path.display().to_string()));
    }
    Some((Value::Object(out), messaging, socket_files))
}

/// Reports each socket of `messaging`, written in the file of `socket_files` at the same index, whose address is also
/// a path of `doc`.
pub(crate) fn addresses_clash(
    doc: &Value,
    messaging: &crate::asyncapi::Messaging,
    socket_files: &[&PathBuf],
    diags: &mut Diagnostics,
) {
    let paths: Vec<String> =
        doc.keyword(Member::Paths).and_then(Value::as_object).into_iter().flatten().map(|(p, _)| shape(p)).collect();
    for (socket, file) in messaging.model.sockets.iter().zip(socket_files) {
        if paths.contains(&shape(&socket.address)) {
            let message =
                format!("`{}` is also a path of an OpenAPI file: one path serves one of them", socket.address);
            diags.push(Diagnostic {
                file: Some(file.display().to_string().into()),
                ..Diagnostic::error(join(&socket.pointer, Member::Address.as_str()), message)
            });
        }
    }
}

/// Returns `path` with each `{parameter}` empty: two paths that differ only in the names of their parameters match the
/// same requests.
fn shape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut inside = false;
    for c in path.chars() {
        match c {
            '{' => {
                inside = true;
                out.push_str("{}");
            }
            '}' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// Returns the (host, base path) of a document with exactly one server, its variables at their defaults. `None` with
/// several servers or when a variable's alternatives change the base path: folding would drop them. Alternatives
/// that only change the host (`http` or `https`) do not matter: the client's base URL picks the host.
fn one_server(doc: &Value) -> Option<(String, String)> {
    let [server] = doc.keyword(Member::Servers)?.as_array()?.as_slice() else { return None };
    let template = server.keyword(Member::Url)?.as_str()?;
    let vars = server.keyword(Member::Variables).and_then(Value::as_object);
    let expand = |pick: &dyn Fn(&str, &Value) -> Option<String>| -> Option<(String, String)> {
        let mut url = template.to_owned();
        for (name, var) in vars.into_iter().flatten() {
            url = url.replace(&format!("{{{name}}}"), &pick(name, var)?);
        }
        let (scheme, rest) = url.split_once("://")?;
        let (host, base) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        Some((format!("{scheme}://{host}"), base.trim_end_matches('/').to_owned()))
    };
    let default = |_: &str, v: &Value| v.keyword(Keyword::Default)?.as_str().map(str::to_owned);
    let found = expand(&default)?;
    for (name, var) in vars.into_iter().flatten() {
        for alt in json::array(var, Keyword::Enum).filter_map(Value::as_str) {
            let pick = |n: &str, v: &Value| if n == name { Some(alt.to_owned()) } else { default(n, v) };
            if expand(&pick)?.1 != found.1 {
                return None;
            }
        }
    }
    Some(found)
}

/// Returns one file of `specs`, read with `read`, bundled against its directory and upgraded to 3.2, and whether it
/// is an AsyncAPI file.
fn one(
    path: &Path,
    specs: &[PathBuf],
    read: resolve::Read<'_>,
    diags: &mut Diagnostics,
    messaging: &mut crate::asyncapi::Messaging,
) -> Option<(Value, bool)> {
    let base = resolve::Base::new(path.parent()).reading(read);
    let value = match base.load(path) {
        Ok((v, _)) => v,
        Err(d) => {
            diags.push(d);
            return None;
        }
    };
    if crate::asyncapi::read::is_asyncapi(&value) {
        let value = resolve::inline_externals(value, base, specs, diags);
        let (openapi, mut read) = crate::asyncapi::read(&value, diags)?;
        read.written_in(path);
        messaging.extend(read);
        return Some((openapi, true));
    }
    let value = resolve::bundle_with(value, base, diags);
    let (openapi, steps) = upgrade::to_v32(value, diags)?;
    let mut upgraded = crate::asyncapi::Messaging::upgraded_by(steps);
    upgraded.written_in(path);
    messaging.extend(upgraded);
    Some((openapi, false))
}

/// Runs `f` on every path item of `doc` that the root `servers` apply to: those of `paths`, `webhooks` and
/// `components.pathItems`.
fn each_item(doc: &mut Map<String, Value>, mut f: impl FnMut(&mut Map<String, Value>)) {
    for (k, v) in doc.iter_mut() {
        let items = match Member::of(k) {
            Some(Member::Paths | Member::Webhooks) => Some(v),
            Some(Member::Components) => v.get_mut(Member::PathItems.as_str()),
            _ => None,
        };
        for item in items.into_iter().flat_map(values) {
            if let Value::Object(item) = item {
                f(item);
            }
        }
    }
}

/// Returns the values of `v` when it is an object.
fn values(v: &mut Value) -> impl Iterator<Item = &mut Value> {
    v.as_object_mut().into_iter().flat_map(|m| m.values_mut())
}

/// The path item field with the operations of methods that have no field of their own (3.2 section 4.9).
const ADDITIONAL: &str = Member::AdditionalOperations.as_str();

/// Adds the path items of `from` to `into`. Two files may share a path but not a method of it.
///
/// `servers`, `parameters` and the other fields that the files of a shared path do not agree on move from the path
/// item onto the operations of the file that set them. So no file's operations get a field of another file.
fn items(into: &mut Map<String, Value>, from: Value, key: &str, diags: &mut Diagnostics) {
    let Value::Object(from) = from else { return };
    for (path, item) in from {
        let Value::Object(mut item) = item else { continue };
        let Some(Value::Object(have)) = into.get_mut(&path) else {
            into.insert(path, Value::Object(item));
            continue;
        };
        let mut differing: Vec<String> = have
            .keys()
            .chain(item.keys())
            .filter(|k| !METHODS.contains(&k.as_str()) && *k != ADDITIONAL && have.get(*k) != item.get(*k))
            .cloned()
            .collect();
        differing.sort_unstable();
        differing.dedup();
        for k in differing {
            for owner in [&mut *have, &mut item] {
                if let Some(value) = owner.remove(&k) {
                    onto_operations(owner, &k, &value);
                }
            }
        }
        let at = |k: &str| join(&join(&join(&Pointer::root(), key), &path), k);
        for (k, v) in item {
            match (have.get_mut(&k), v) {
                (None, v) => {
                    have.insert(k, v);
                }
                (Some(old), v) if *old == v => {}
                (Some(Value::Object(ops)), Value::Object(added)) if k == ADDITIONAL => {
                    for (method, op) in added {
                        match ops.get(&method) {
                            None => {
                                ops.insert(method, op);
                            }
                            Some(old) if *old == op => {}
                            Some(_) => diags.error(
                                join(&at(ADDITIONAL), &method),
                                format!("`{method} {path}` is also described by an earlier file"),
                            ),
                        }
                    }
                }
                (Some(_), _) => {
                    diags.error(at(&k), format!("`{} {path}` is also described by an earlier file", k.to_uppercase()));
                }
            }
        }
    }
}

/// Gives each operation of a path item the field `key` of the path item. An operation's own field wins. Parameters
/// add up: an operation's parameter replaces the one of the path item with its name and location.
fn onto_operations(item: &mut Map<String, Value>, key: &str, value: &Value) {
    let give = |op: &mut Value| {
        let Value::Object(op) = op else { return };
        match (Member::of(key), value) {
            (Some(Member::Parameters), Value::Array(shared)) => {
                let Value::Array(own) = op.entry(key).or_insert_with(|| Value::Array(vec![])) else { return };
                let id = |p: &Value| (p.keyword(Member::Name).cloned(), p.keyword(Member::In).cloned());
                let added: Vec<Value> = shared
                    .iter()
                    .filter(|p| !own.iter().any(|o| o == *p || (o.keyword(Member::Name).is_some() && id(o) == id(p))))
                    .cloned()
                    .collect();
                own.extend(added);
            }
            _ => {
                op.entry(key).or_insert_with(|| value.clone());
            }
        }
    };
    for (k, op) in item.iter_mut() {
        if METHODS.contains(&k.as_str()) {
            give(op);
        } else if k == ADDITIONAL
            && let Value::Object(ops) = op
        {
            ops.values_mut().for_each(give);
        }
    }
}

/// Returns `v` without its own `summary` and `description`: text for people, which two files of one product word
/// differently.
fn without_text(v: &Value) -> Value {
    let mut v = v.clone();
    if let Value::Object(m) = &mut v {
        m.remove(Keyword::Summary.as_str());
        m.remove(Keyword::Description.as_str());
    }
    v
}

/// Adds the components of `from` to `into`. The same name for two different values is an error, unless they differ
/// only in their `summary` or `description`: the first file's text stays, with a warning.
fn components(into: &mut Map<String, Value>, from: Value, diags: &mut Diagnostics) {
    let Value::Object(from) = from else { return };
    for (kind, group) in from {
        let Value::Object(group) = group else { continue };
        let have = into.entry(kind.clone()).or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(have) = have else { continue };
        for (name, v) in group {
            match have.get(&name) {
                None => {
                    have.insert(name, v);
                }
                Some(old) if *old == v => {}
                Some(old) if without_text(old) == without_text(&v) => diags.warning(
                    join(&join(&Pointer::from_escaped("/components"), &kind), &name),
                    format!(
                        "`{name}` differs from the {kind} entry of an earlier file only in its text: that text stays. \
                         Make both texts the same"
                    ),
                ),
                Some(_) => diags.error(
                    join(&join(&Pointer::from_escaped("/components"), &kind), &name),
                    format!("`{name}` is a different {kind} entry in an earlier file"),
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The files of one test, in memory.
    #[derive(Default)]
    struct Files(std::cell::RefCell<std::collections::BTreeMap<PathBuf, String>>);

    impl Files {
        fn read(&self, path: &Path) -> Result<String, crate::error::Error> {
            self.0.borrow().get(path).cloned().ok_or_else(|| crate::error::Error::Io {
                path: path.to_path_buf(),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"),
            })
        }
    }

    /// Adds `v` as the file `name` and returns its path.
    fn write(files: &Files, name: &str, v: &Value) -> PathBuf {
        let path = Path::new("/memory").join(name);
        files.0.borrow_mut().insert(path.clone(), v.to_string());
        path
    }

    fn file(path: &str, base: &str, schema: &Value) -> Value {
        json!({
            "openapi": "3.1.0", "info": {"title": path, "version": "1"},
            "servers": [{"url": "{scheme}://{host}{basePath}", "variables": {
                "scheme": {"default": "https"}, "host": {"default": "localhost"}, "basePath": {"default": base}}}],
            "paths": {path: {"get": {"operationId": path.trim_start_matches('/'), "responses": {"200": {
                "description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Id"}}}}}}}},
            "components": {"schemas": {"Id": schema}}
        })
    }

    /// A channel at the address of an OpenAPI path would take that path's requests: generation stops at the channel,
    /// unless an overlay removes the path.
    #[test]
    #[cfg(feature = "overlays")]
    fn a_channel_at_a_path_of_an_openapi_file_is_an_error() {
        let dir = Files::default();
        let openapi = json!({
            "openapi": "3.1.0", "info": {"title": "Orders", "version": "1"},
            "paths": {"/orders/{id}": {"get": {
                "operationId": "order",
                "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}],
                "responses": {"204": {"description": "ok"}}
            }}}
        });
        let asyncapi = json!({
            "asyncapi": "3.1.0", "info": {"title": "Orders", "version": "1"},
            "servers": {"live": {"host": "shop.example.com", "protocol": "wss"}},
            "channels": {"order": {"address": "/orders/{orderId}", "messages": {"status": {"payload": {"type": "string"}}}}},
            "operations": {"sendStatus": {"action": "send", "channel": {"$ref": "#/channels/order"}}}
        });
        let overlay = json!({
            "overlay": "1.1.0", "info": {"title": "Live orders", "version": "1"},
            "actions": [{"target": "$.paths['/orders/{id}']", "remove": true}]
        });
        let files = [write(&dir, "orders.json", &openapi), write(&dir, "live.json", &asyncapi)];
        let removed = [write(&dir, "overlay.json", &overlay)];
        for (overlays, clashes) in [(&[][..], 1), (&removed[..], 0)] {
            let loaded = crate::load::load_paths_with(&files, overlays, &|p| dir.read(p));
            let errors: Vec<_> = loaded.diagnostics.iter().filter(|d| d.level == crate::diag::Level::Error).collect();
            assert_eq!(errors.len(), clashes, "{errors:?}");
            assert!(errors.iter().all(|e| e.file.as_deref() == Some("/memory/live.json")), "{errors:?}");
        }
    }

    /// Paths that differ only in the names of their parameters have one shape. The text after a parameter stays.
    #[test]
    fn a_path_shape_empties_only_its_parameters() {
        assert_eq!(shape("/orders/{orderId}/lines"), shape("/orders/{id}/lines"));
        assert_eq!(shape("/orders/{id}/lines"), "/orders/{}/lines");
    }

    /// A schema of another file's `components` is inlined unless that file is one of the inputs. A schema that contains
    /// itself takes a numbered name when the file or another such schema has its name.
    #[test]
    fn an_asyncapi_file_inlines_a_component_of_a_file_it_does_not_merge() {
        let dir = Files::default();
        let price = json!({"components": {"schemas": {"Price": {"type": "number", "minimum": 0}}}});
        write(&dir, "catalog.json", &price);
        let category = json!({"type": "object", "properties": {
            "name": {"type": "string"}, "children": {"type": "array", "items": {"$ref": "category.json"}}}});
        write(&dir, "category.json", &category);
        let shelf = |file: &str| json!({"type": "object", "properties": {"below": {"$ref": file}}});
        write(&dir, "north/shelf.json", &shelf("shelf.json"));
        write(&dir, "south/shelf.json", &shelf("shelf.json"));
        let messages = json!({
            "price": {"payload": {"$ref": "catalog.json#/components/schemas/Price"}},
            "tree": {"payload": {"$ref": "category.json"}},
            "north": {"payload": {"$ref": "north/shelf.json"}},
            "south": {"payload": {"$ref": "south/shelf.json"}}
        });
        let live = write(
            &dir,
            "live.json",
            &json!({
                "asyncapi": "3.1.0", "info": {"title": "Catalog", "version": "1"},
                "servers": {"live": {"host": "shop.example.com", "protocol": "wss"}},
                "channels": {"catalog": {"address": "/catalog", "messages": messages}},
                "operations": {"sendCatalog": {"action": "send", "channel": {"$ref": "#/channels/catalog"}}},
                "components": {"schemas": {"category": {"type": "string"}}}
            }),
        );
        let loaded = crate::load::load_paths_with(&[live], &[], &|p| dir.read(p));
        assert!(!loaded.diagnostics.has_errors(), "{:?}", loaded.diagnostics);
        let schemas = &loaded.value.unwrap()["components"]["schemas"];
        assert_eq!(schemas["price"], json!({"type": "number", "minimum": 0}));
        assert_eq!(schemas["tree"]["properties"]["children"]["items"]["$ref"], "#/components/schemas/category2");
        assert_eq!(schemas["category"], json!({"type": "string"}));
        let below = |message: &str| schemas[message]["properties"]["below"]["$ref"].clone();
        assert_eq!([below("north"), below("south")], ["#/components/schemas/shelf", "#/components/schemas/shelf2"]);
    }

    /// An AsyncAPI file split across files reads as one: a message in another file and a payload schema of a third that
    /// contains itself, which gets a name of its own.
    #[test]
    fn an_asyncapi_file_reads_its_external_references() {
        let dir = Files::default();
        let category = json!({"type": "object", "properties": {
            "name": {"type": "string"}, "children": {"type": "array", "items": {"$ref": "category.json"}}}});
        write(&dir, "category.json", &category);
        write(&dir, "messages.json", &json!({"tree": {"payload": {"$ref": "category.json"}}}));
        let live = write(
            &dir,
            "live.json",
            &json!({
                "asyncapi": "3.1.0", "info": {"title": "Catalog", "version": "1"},
                "servers": {"live": {"host": "shop.example.com", "protocol": "wss"}},
                "channels": {"catalog": {"address": "/catalog", "messages": {"tree": {"$ref": "messages.json#/tree"}}}},
                "operations": {"sendTree": {"action": "send", "channel": {"$ref": "#/channels/catalog"}}}
            }),
        );
        let loaded = crate::load::load_paths_with(&[live], &[], &|p| dir.read(p));
        assert!(!loaded.diagnostics.has_errors(), "{:?}", loaded.diagnostics);
        assert_eq!(loaded.messaging.model.sockets.len(), 1);
        let schemas = &loaded.value.unwrap()["components"]["schemas"];
        assert_eq!(schemas["tree"]["properties"]["children"]["items"]["$ref"], "#/components/schemas/category");
        assert_eq!(schemas["category"]["properties"]["children"]["items"]["$ref"], "#/components/schemas/category");
    }

    /// An AsyncAPI file beside the OpenAPI file of its module: a payload that refers to a schema of that file is that
    /// schema, not a copy, and the OpenAPI servers stay those of the whole document.
    #[test]
    fn an_asyncapi_file_shares_the_schemas_and_servers_of_its_openapi_file() {
        let dir = Files::default();
        let product = json!({"type": "object", "properties": {"name": {"type": "string"}}});
        let catalog = write(&dir, "catalog.json", &file("/products", "/api/v1", &product));
        let live = write(
            &dir,
            "live.json",
            &json!({
                "asyncapi": "3.1.0", "info": {"title": "Catalog", "version": "1"},
                "servers": {"live": {"host": "localhost", "protocol": "wss"}},
                "channels": {"catalog": {"address": "/products/live", "messages": {
                    "change": {"payload": {"$ref": "catalog.json#/components/schemas/Id"}}}}},
                "operations": {"sendChange": {"action": "send", "channel": {"$ref": "#/channels/catalog"}}}
            }),
        );
        let mut diags = Diagnostics::default();
        let v = merge(&[catalog, live], &|p| dir.read(p), &mut diags).unwrap().0;
        assert!(!diags.has_errors(), "{diags:?}");
        let schemas = v["components"]["schemas"].as_object().unwrap();
        assert_eq!(
            v["components"]["schemas"]["catalogServerMessage"]["oneOf"],
            json!([{"$ref": "#/components/schemas/Id"}])
        );
        assert!(!schemas.contains_key("Id2"), "{schemas:#?}");
        assert_eq!(v["servers"][0]["variables"]["basePath"]["default"], "/api/v1");
        assert!(v["paths"]["/products"].get("servers").is_none(), "{v:#}");
    }

    #[test]
    fn each_file_keeps_its_servers_and_shared_components_merge() {
        let dir = Files::default();
        let id = json!({"type": "string", "pattern": "^@"});
        let a = write(&dir, "a.json", &file("/login", "/api/client/v3", &id));
        let b = write(&dir, "b.json", &file("/media", "/api/media/v1", &id));
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        assert!(!d.has_errors(), "{d:?}");
        // One host and two base paths: each base path moves into its file's paths.
        assert_eq!(v["servers"], json!([{"url": "https://localhost"}]));
        assert!(v["paths"]["/api/client/v3/login"]["get"].is_object(), "{:#}", v["paths"]);
        assert!(v["paths"]["/api/media/v1/media"]["get"].is_object());
        assert_eq!(v["components"]["schemas"]["Id"]["pattern"], "^@");
    }

    /// A diagnostic of one file names the file. A path that two files describe alike merges, an extra operation too.
    /// Each operation of a file on its own host, the extra ones too, takes the servers of its file.
    #[test]
    fn files_merge_their_alike_paths_and_keep_their_hosts() {
        let dir = Files::default();
        let ok = json!({"200": {"description": "ok"}});
        let on = |host: &str, path: &str, extra: &[&str]| {
            let mut doc = file(path, "/v3", &json!({"type": "string", "nullable": true}));
            doc["servers"][0]["variables"]["host"]["default"] = json!(host);
            let mut more = Map::new();
            for method in extra {
                more.insert((*method).to_owned(), json!({"operationId": method.to_lowercase(), "responses": ok}));
            }
            doc["paths"]["/stock"] =
                json!({"get": {"operationId": "getStock", "responses": ok}, "additionalOperations": more});
            doc
        };
        let files = [
            write(&dir, "a.json", &on("a.example.com", "/login", &["COPY"])),
            write(&dir, "b.json", &on("a.example.com", "/media", &["COPY", "MOVE"])),
        ];
        let mut d = Diagnostics::default();
        merge(&files, &|p| dir.read(p), &mut d).unwrap();
        assert!(!d.has_errors(), "{d:?}");
        assert!(
            d.iter().any(|x| x.file.as_deref() == Some("/memory/a.json")
                && x.pointer.as_str().starts_with("/components/schemas/Id")),
            "{d:?}"
        );
        let files = [
            write(&dir, "c.json", &on("c.example.com", "/login", &["COPY"])),
            write(&dir, "d.json", &on("d.example.com", "/media", &[])),
        ];
        let v = merge(&files, &|p| dir.read(p), &mut Diagnostics::default()).unwrap().0;
        let copy = v["paths"].as_object().unwrap().values().find_map(|item| item.pointer("/additionalOperations/COPY"));
        assert!(copy.is_some_and(|op| op.get("servers").is_some()), "{:#}", v["paths"]);
    }

    /// Two files of one product may word a shared component differently: it merges with the first file's text and a
    /// warning. Any other difference stays an error.
    #[test]
    fn a_component_that_differs_only_in_its_text_merges() {
        let dir = Files::default();
        let merged = |second: Value| {
            let first = json!({"type": "http", "scheme": "bearer", "description": "The token of an account"});
            let mut login = file("/login", "/v3", &json!({"type": "string"}));
            let mut media = file("/media", "/v3", &json!({"type": "string"}));
            login["components"]["securitySchemes"] = json!({"bearer": first});
            media["components"]["securitySchemes"] = json!({"bearer": second});
            let files = [write(&dir, "login.json", &login), write(&dir, "media.json", &media)];
            let mut diags = Diagnostics::default();
            let v = merge(&files, &|p| dir.read(p), &mut diags).unwrap().0;
            (v, diags)
        };
        let (v, mut worded) = merged(json!({"type": "http", "scheme": "bearer", "description": "Your access token"}));
        assert!(!worded.refused(), "{worded:?}");
        assert_eq!(worded.iter().count(), 1, "{worded:?}");
        assert_eq!(v["components"]["securitySchemes"]["bearer"]["description"], "The token of an account");
        let (_, mut other) = merged(json!({"type": "http", "scheme": "basic"}));
        assert!(other.refused(), "{other:?}");
    }

    /// Files that differ in `jsonSchemaDialect` or `$self` stop generation: the second's schemas would be read in the
    /// first's dialect.
    #[test]
    fn files_that_differ_in_dialect_or_identity_refuse_generation() {
        let id = json!({"type": "string"});
        for (key, first, second) in [
            (
                "jsonSchemaDialect",
                "https://json-schema.org/draft/2020-12/schema",
                "http://json-schema.org/draft-07/schema#",
            ),
            ("$self", "https://example.com/a", "https://example.com/b"),
        ] {
            let dir = Files::default();
            let merged = |names: [&str; 2], values: [&str; 2]| {
                let mut login = file("/login", "/v3", &id);
                let mut media = file("/media", "/v3", &id);
                login[key] = json!(values[0]);
                media[key] = json!(values[1]);
                let files = [write(&dir, names[0], &login), write(&dir, names[1], &media)];
                let mut diags = Diagnostics::default();
                merge(&files, &|p| dir.read(p), &mut diags).unwrap();
                diags
            };
            let mut differing = merged(["login.json", "media.json"], [first, second]);
            assert!(differing.refused(), "{key}: {differing:?}");
            let mut agreeing = merged(["login2.json", "media2.json"], [first, first]);
            assert!(!agreeing.refused(), "{key} agrees: {agreeing:?}");
        }
    }

    /// A path of `paths` or `components.pathItems` keeps the servers of its file. A callback goes to a URL of the
    /// request, so no file's servers reach it.
    #[test]
    fn files_on_different_hosts_keep_their_servers() {
        let dir = Files::default();
        let mut b = file("/media", "/v1", &json!({"type": "string"}));
        b["servers"] = json!([{"url": "https://media.example.org/v1"}]);
        b["components"]["callbacks"] =
            json!({"Done": {"{$request.body#/done}": {"post": {"responses": {"204": {"description": "ok"}}}}}});
        b["components"]["pathItems"] = json!({"Thumbnail": {"get": {"responses": {"204": {"description": "ok"}}}}});
        let a = write(&dir, "a.json", &file("/login", "/v3", &json!({"type": "string"})));
        let b = write(&dir, "b.json", &b);
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        assert_eq!(v["paths"]["/media"]["servers"][0]["url"], "https://media.example.org/v1");
        assert_eq!(v["paths"]["/login"]["servers"][0]["url"], "{scheme}://{host}{basePath}");
        assert_eq!(v["components"]["pathItems"]["Thumbnail"]["servers"][0]["url"], "https://media.example.org/v1");
        assert!(v["components"]["callbacks"]["Done"]["{$request.body#/done}"].get("servers").is_none(), "{v:#}");
    }

    #[test]
    fn one_name_for_two_components_is_an_error() {
        let dir = Files::default();
        let a = write(&dir, "a.json", &file("/login", "/v3", &json!({"type": "string"})));
        let b = write(&dir, "b.json", &file("/media", "/v3", &json!({"type": "integer"})));
        let mut d = Diagnostics::default();
        merge(&[a, b], &|p| dir.read(p), &mut d);
        assert!(d.iter().any(|x| x.message.contains("`Id` is a different schemas entry")), "{d:?}");
    }

    #[test]
    fn one_method_in_two_files_is_an_error() {
        let dir = Files::default();
        let id = json!({"type": "string"});
        let mut b = file("/login", "/v3", &id);
        b["paths"]["/login"]["get"]["operationId"] = json!("again");
        let a = write(&dir, "a.json", &file("/login", "/v3", &id));
        let b = write(&dir, "b.json", &b);
        let mut d = Diagnostics::default();
        let v = merge(&[a, b.clone()], &|p| dir.read(p), &mut d).unwrap().0;
        let errors: Vec<(String, String)> = d.iter().map(|x| (x.location(), x.message.clone())).collect();
        assert_eq!(
            errors,
            [(
                format!("{}#/paths/~1login/get", b.display()),
                "`GET /login` is also described by an earlier file".to_owned()
            )]
        );
        assert_eq!(v["paths"]["/login"]["get"]["operationId"], "login", "the first file's");
    }

    /// Each file is its own API, so two may use one `operationId`. Generation stops at the second and says how to
    /// rename one of them.
    #[test]
    fn one_operation_id_in_two_files_asks_for_a_rename() {
        let dir = Files::default();
        let id = json!({"type": "string"});
        let mut b = file("/media", "/v3", &id);
        b["paths"]["/media"]["get"]["operationId"] = json!("login");
        let a = write(&dir, "a.json", &file("/login", "/v3", &id));
        let b = write(&dir, "b.json", &b);
        let Err(d) = crate::generate::generate_from(&[a, b], &crate::emit::Options::default(), &|p| dir.read(p)) else {
            panic!("one operationId in two files must fail")
        };
        let messages: Vec<&str> = d.iter().map(|x| x.message.as_str()).collect();
        assert!(
            messages.iter().any(|m| m.starts_with("operationId `login` is also used at")
                && m.ends_with(
                    "rename one of the two, in the description or with an overlay action that updates its `operationId`"
                )),
            "{messages:?}"
        );
    }

    /// Two files on different hosts share a path with different methods. Each method keeps its own file's servers.
    #[test]
    fn methods_of_one_path_keep_the_servers_of_their_file() {
        let dir = Files::default();
        let id = json!({"type": "string"});
        let a = file("/login", "/v3", &id);
        let mut b = file("/login", "/v3", &id);
        b["servers"] = json!([{"url": "https://other.example.org/v3"}]);
        let get = b["paths"]["/login"]["get"].take();
        b["paths"]["/login"] = json!({"post": get});
        let a = write(&dir, "a.json", &a);
        let b = write(&dir, "b.json", &b);
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        assert!(!d.has_errors(), "{d:?}");
        let item = &v["paths"]["/login"];
        let servers = |m: &str| item[m].get("servers").unwrap_or_else(|| &item["servers"]).clone();
        assert_eq!(
            servers("get"),
            json!([{"url": "{scheme}://{host}{basePath}", "variables": {
            "scheme": {"default": "https"}, "host": {"default": "localhost"}, "basePath": {"default": "/v3"}}}]),
            "{item:#}"
        );
        assert_eq!(servers("post"), json!([{"url": "https://other.example.org/v3"}]), "{item:#}");
    }

    /// Two files share `/login`: `a` has `GET` and `b` has `POST`. `edit_a` and `edit_b` change their path items.
    fn shared_path(edit_a: impl Fn(&mut Value), edit_b: impl Fn(&mut Value)) -> (Value, Diagnostics) {
        let dir = Files::default();
        let id = json!({"type": "string"});
        let mut a = file("/login", "/v3", &id);
        let mut b = file("/login", "/v3", &id);
        let get = b["paths"]["/login"]["get"].take();
        b["paths"]["/login"] = json!({"post": get});
        edit_a(&mut a["paths"]["/login"]);
        edit_b(&mut b["paths"]["/login"]);
        let a = write(&dir, "a.json", &a);
        let b = write(&dir, "b.json", &b);
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        (v["paths"]["/login"].clone(), d)
    }

    fn names(op: &Value) -> Vec<&str> {
        op["parameters"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).collect()
    }

    #[test]
    fn a_field_of_one_file_stays_with_its_operations() {
        let q = json!([{"name": "q", "in": "query", "schema": {"type": "string"}}]);
        let (item, d) = shared_path(|_| {}, |b| b["parameters"] = q.clone());
        assert!(!d.has_errors(), "{d:?}");
        assert_eq!((names(&item["get"]), names(&item["post"])), (vec![], vec!["q"]), "{item:#}");
        assert!(item.get("parameters").is_none(), "on the path item it would reach `GET`: {item:#}");
        let (item, _) = shared_path(|a| a["parameters"] = q.clone(), |_| {});
        assert_eq!((names(&item["get"]), names(&item["post"])), (vec!["q"], vec![]), "{item:#}");
        assert!(item.get("parameters").is_none(), "{item:#}");
    }

    #[test]
    fn path_parameters_add_to_those_of_an_operation() {
        let (item, _) = shared_path(
            |_| {},
            |b| {
                b["parameters"] = json!([{"name": "q", "in": "query"}, {"name": "id", "in": "query"}]);
                b["post"]["parameters"] = json!([{"name": "id", "in": "query", "required": true}]);
            },
        );
        assert_eq!(names(&item["post"]), ["id", "q"], "{item:#}");
        assert_eq!(item["post"]["parameters"][0]["required"], true, "the operation's own wins");
    }

    #[test]
    fn additional_operations_merge_by_method() {
        let op = |id: &str| json!({"operationId": id, "responses": {"204": {"description": "ok"}}});
        let (item, d) = shared_path(
            |a| a["additionalOperations"] = json!({"COPY": op("copy")}),
            |b| b["additionalOperations"] = json!({"LINK": op("link")}),
        );
        assert!(!d.has_errors(), "{d:?}");
        assert_eq!(item["additionalOperations"]["COPY"]["operationId"], "copy");
        assert_eq!(item["additionalOperations"]["LINK"]["operationId"], "link");
        let (_, d) = shared_path(
            |a| a["additionalOperations"] = json!({"COPY": op("copy")}),
            |b| b["additionalOperations"] = json!({"COPY": op("again")}),
        );
        let messages: Vec<&str> = d.iter().map(|x| x.message.as_str()).collect();
        assert_eq!(messages, ["`COPY /login` is also described by an earlier file"]);
    }

    #[test]
    fn tags_merge_by_name() {
        let dir = Files::default();
        let id = json!({"type": "string"});
        let mut a = file("/login", "/v3", &id);
        a["tags"] = json!([{"name": "auth"}]);
        let mut b = file("/media", "/v3", &id);
        b["tags"] = json!([{"name": "auth", "description": "again"}, {"name": "media"}]);
        let a = write(&dir, "a.json", &a);
        let b = write(&dir, "b.json", &b);
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        assert_eq!(v["tags"], json!([{"name": "auth"}, {"name": "media"}]));
    }

    /// Files with different top-level `security` keep it on their own operations: one file's requirement never
    /// reaches another's.
    #[test]
    fn each_file_keeps_its_security() {
        let dir = Files::default();
        let mut a = file("/login", "/v3", &json!({"type": "string"}));
        a["security"] = json!([{"key": []}]);
        let a = write(&dir, "a.json", &a);
        let b = write(&dir, "b.json", &file("/media", "/v3", &json!({"type": "string"})));
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        assert!(v.get("security").is_none(), "{v:#}");
        assert_eq!(v["paths"]["/login"]["get"]["security"], json!([{"key": []}]), "{:#}", v["paths"]);
        assert!(v["paths"]["/media"]["get"].get("security").is_none(), "{:#}", v["paths"]);
    }

    /// A file's `security` reaches its operations wherever they are: behind a `$ref` to a path item, of `components` or
    /// not, and in callbacks, inline or by `$ref`, of any method.
    #[test]
    fn each_file_keeps_its_security_on_every_operation() {
        let dir = Files::default();
        let op = |id: &str| json!({"operationId": id, "responses": {"204": {"description": "ok"}}});
        let callback = json!({"{$request.body#/url}": {"post": op("cb_inline")}});
        let mut a = file("/login", "/v3", &json!({"type": "string"}));
        a["security"] = json!([{"key": []}]);
        a["paths"]["/secret"] = json!({"$ref": "#/components/pathItems/Secret"});
        a["paths"]["/login"]["get"]["callbacks"] =
            json!({"inline": callback, "shared": {"$ref": "#/components/callbacks/Done"}});
        let mut purge = op("purge");
        purge["callbacks"] = json!({"gone": {"{$request.body#/gone}": {"post": op("cb_purge")}}});
        a["paths"]["/login"]["additionalOperations"] = json!({"PURGE": purge});
        a["components"]["pathItems"] = json!({"Secret": {"get": op("secret")}});
        a["components"]["callbacks"] = json!({"Done": {"{$request.body#/done}": {"post": op("cb_shared")}}});
        a["paths"]["/stock"] = json!({"$ref": "#/x-items/stock"});
        let mut stock = op("stock");
        stock["callbacks"] = json!({"counted": {"$ref": "#/x-callbacks/counted"}});
        a["x-items"] = json!({"stock": {"get": stock}});
        a["x-callbacks"] = json!({"counted": {"{$request.body#/counted}": {"post": op("cb_counted")}}});
        let a = write(&dir, "a.json", &a);
        let b = write(&dir, "b.json", &file("/media", "/v3", &json!({"type": "string"})));
        let mut d = Diagnostics::default();
        let v = merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0;
        let key = json!([{"key": []}]);
        assert_eq!(v["components"]["pathItems"]["Secret"]["get"]["security"], key, "{v:#}");
        assert_eq!(v["components"]["callbacks"]["Done"]["{$request.body#/done}"]["post"]["security"], key, "{v:#}");
        let inline = &v["paths"]["/login"]["get"]["callbacks"]["inline"]["{$request.body#/url}"]["post"];
        assert_eq!(inline["security"], key, "{v:#}");
        let purged = &v["paths"]["/login"]["additionalOperations"]["PURGE"]["callbacks"]["gone"];
        assert_eq!(purged["{$request.body#/gone}"]["post"]["security"], key, "{v:#}");
        assert_eq!(v["x-items"]["stock"]["get"]["security"], key, "{v:#}");
        assert_eq!(v["x-callbacks"]["counted"]["{$request.body#/counted}"]["post"]["security"], key, "{v:#}");
    }

    #[test]
    fn a_diagnostic_names_its_file() {
        let dir = Files::default();
        let id = json!({"$ref": "#/components/schemas/Nope"});
        let a = write(&dir, "a.json", &file("/login", "/v3", &json!({"type": "string"})));
        let b = write(&dir, "b.json", &file("/media", "/v3", &id));
        let mut d = Diagnostics::default();
        merge(&[a, b.clone()], &|p| dir.read(p), &mut d);
        let file = b.display().to_string();
        assert!(!d.is_empty() && d.iter().all(|x| x.file.as_deref() == Some(file.as_str())), "{d:?}");
    }

    #[test]
    fn a_variable_that_changes_the_base_path_keeps_the_servers() {
        let with = |var: &str, alternatives: Value| {
            let dir = Files::default();
            let id = json!({"type": "string"});
            let mut a = file("/login", "/v3", &id);
            a["servers"][0]["variables"][var]["enum"] = alternatives;
            let a = write(&dir, "a.json", &a);
            let b = write(&dir, "b.json", &file("/media", "/v1", &id));
            let mut d = Diagnostics::default();
            merge(&[a, b], &|p| dir.read(p), &mut d).unwrap().0
        };
        let folded = with("scheme", json!(["https", "http"]));
        assert!(folded["paths"]["/v3/login"].is_object(), "the scheme changes only the host: {:#}", folded["paths"]);
        let kept = with("basePath", json!(["/v3", "/v4"]));
        assert!(kept["paths"]["/login"]["servers"].is_array(), "{:#}", kept["paths"]);
    }
}
