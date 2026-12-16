//! | OpenAPI 3.1 | OpenAPI 3.2 |
//! | --- | --- |
//! | Array-form `items` under a `$schema` of JSON Schema 2019-09 or older | `prefixItems` |
//! | `dependencies` (JSON Schema draft 7 and older) | `dependentRequired` and `dependentSchemas` |
//! | An object where an array is required | An array of its values |
//! | `xml.attribute` and `xml.wrapped` | `xml.nodeType`; with both, `attribute` wins |
//! | `x-tagGroups` | `tags[].parent`, only when the mapping is unambiguous |
//! | Registered `x-oai-*` extensions | The 3.2 fields they carry: `$self`, `additionalOperations`, `itemSchema`, `itemEncoding`, `prefixEncoding`, `encoding`, `dataValue`, `serializedValue`, the `name` of a server, the `summary` of a response and the `deprecated` and device authorization flow of a security scheme |
//!
//! What is lost:
//!
//! - `allowReserved` on a parameter that is not in the query. It was inactive in 3.1 and would change meaning in 3.2.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::diag::Diagnostics;
use crate::json;
use crate::json::join;
use crate::spec::{OLDER_DRAFTS, TYPE_NAMES, dialect_id};
use crate::walk::{self, Obj, Visit};

pub(super) fn upgrade(mut doc: Value, diags: &mut Diagnostics) -> Value {
    let drafts = Drafts::new(&doc);
    walk::walk(&mut doc, &mut Migrate { diags, drafts });
    if let Some(root) = doc.as_object_mut() {
        super::extensions::promote(root, &[("x-oai-$self", "$self")], "", diags);
        let mut op_tags = BTreeSet::new();
        collect_op_tags(root, &mut op_tags);
        tag_groups(root, &op_tags);
        root.insert("openapi".into(), json!("3.2.0"));
    }
    doc
}

struct Migrate<'a> {
    diags: &'a mut Diagnostics,
    drafts: Drafts,
}

/// Tells which schemas a JSON Schema draft before 2020-12 governs. The walk visits a schema before its subschemas.
struct Drafts {
    /// The pointer of each `$schema` seen so far, and whether it names an older draft.
    scopes: Vec<(String, bool)>,
    /// Whether `jsonSchemaDialect` names an older draft.
    root: bool,
}

impl Drafts {
    fn new(doc: &Value) -> Self {
        let root = doc.get("jsonSchemaDialect").and_then(Value::as_str).is_some_and(older_draft);
        Self { scopes: vec![], root }
    }

    /// Returns whether the nearest `$schema` of `s`, its own or an enclosing one, names an older draft.
    fn older(&mut self, s: &Obj, ptr: &str) -> bool {
        if let Some(uri) = s.get("$schema").and_then(Value::as_str) {
            self.scopes.push((ptr.to_owned(), older_draft(uri)));
        }
        let encloses = |at: &str| ptr.strip_prefix(at).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        self.scopes.iter().rev().find(|(at, _)| encloses(at)).map_or(self.root, |(_, older)| *older)
    }
}

fn older_draft(uri: &str) -> bool {
    OLDER_DRAFTS.contains(&dialect_id(uri))
}

/// Runs only the repairs. Used for documents that are already 3.2.
pub(super) fn repair_all(mut doc: Value, diags: &mut Diagnostics) -> Value {
    struct Repair<'a>(&'a mut Diagnostics, Drafts);
    impl Visit for Repair<'_> {
        fn schema(&mut self, s: &mut Obj, ptr: &str) {
            let older = self.1.older(s, ptr);
            repair(s, ptr, older, self.0);
            // A MUST in 3.2. For upgraded documents it gets a warning and is not checked.
            if let Some(Value::Object(d)) = s.get("discriminator")
                && !d.contains_key("defaultMapping")
                && let Some(prop) = d.get("propertyName").and_then(Value::as_str)
                && discriminator_maybe_optional(s, prop)
            {
                self.0.error(
                    join(ptr, "discriminator"),
                    format!("discriminator property `{prop}` is optional, so `defaultMapping` is required"),
                );
            }
        }
    }
    let drafts = Drafts::new(&doc);
    walk::walk(&mut doc, &mut Repair(diags, drafts));
    doc
}

impl Visit for Migrate<'_> {
    fn path_item(&mut self, item: &mut Obj, ptr: &str) {
        // Before the walker visits operations. So the promoted ones are migrated too.
        super::extensions::promote(item, &[("x-oai-additionalOperations", "additionalOperations")], ptr, self.diags);
    }

    fn media_type(&mut self, m: &mut Obj, ptr: &str) {
        let pairs = [
            ("x-oai-itemSchema", "itemSchema"),
            ("x-oai-itemEncoding", "itemEncoding"),
            ("x-oai-prefixEncoding", "prefixEncoding"),
        ];
        super::extensions::promote(m, &pairs, ptr, self.diags);
    }

    fn encoding(&mut self, e: &mut Obj, ptr: &str) {
        let pairs = [("x-oai-encoding", "encoding"), ("x-oai-itemEncoding", "itemEncoding")];
        super::extensions::promote(e, &pairs, ptr, self.diags);
    }

    fn example(&mut self, e: &mut Obj, ptr: &str) {
        let pairs = [("x-oai-dataValue", "dataValue"), ("x-oai-serializedValue", "serializedValue")];
        super::extensions::promote(e, &pairs, ptr, self.diags);
    }

    fn server(&mut self, s: &mut Obj, ptr: &str) {
        super::extensions::promote(s, &[("x-oai-name", "name")], ptr, self.diags);
    }

    fn response(&mut self, r: &mut Obj, ptr: &str) {
        super::extensions::promote(r, &[("x-oai-summary", "summary")], ptr, self.diags);
    }

    fn security_scheme(&mut self, s: &mut Obj, ptr: &str) {
        super::extensions::promote(s, &[("x-oai-deprecated", "deprecated")], ptr, self.diags);
        let Some(Value::Object(flows)) = s.get_mut("flows") else { return };
        let at = join(ptr, "flows");
        super::extensions::promote(flows, &[("x-oai-deviceAuthorization", "deviceAuthorization")], &at, self.diags);
        for (name, flow) in flows.iter_mut() {
            if let Value::Object(flow) = flow {
                let pairs = [("x-oai-deviceAuthorizationUrl", "deviceAuthorizationUrl")];
                super::extensions::promote(flow, &pairs, &join(&at, name), self.diags);
            }
        }
    }

    fn schema(&mut self, s: &mut Obj, ptr: &str) {
        let older = self.drafts.older(s, ptr);
        repair(s, ptr, older, self.diags);
        if let Some(Value::Object(xml)) = s.get_mut("xml") {
            let attribute = xml.remove("attribute") == Some(Value::Bool(true));
            let wrapped = xml.remove("wrapped") == Some(Value::Bool(true));
            if attribute && wrapped {
                self.diags.warning(
                    join(ptr, "xml"),
                    "`wrapped` and `attribute` cannot both be true: `attribute` is used. Remove `wrapped`",
                );
            }
            if !xml.contains_key("nodeType") {
                if attribute {
                    xml.insert("nodeType".into(), json!("attribute"));
                } else if wrapped {
                    xml.insert("nodeType".into(), json!("element"));
                }
            }
        }
        if let Some(Value::Object(d)) = s.get("discriminator")
            && !d.contains_key("defaultMapping")
            && let Some(prop) = d.get("propertyName").and_then(Value::as_str)
            && discriminator_maybe_optional(s, prop)
        {
            self.diags.warning(
                join(ptr, "discriminator"),
                format!(
                    "discriminator property `{prop}` is optional and has no `defaultMapping`: values without it fall \
                     back to an untyped variant. Add it to `required` or set `defaultMapping`"
                ),
            );
        }
    }

    fn parameter(&mut self, p: &mut Obj, ptr: &str) {
        // Before 3.2 `allowReserved` only applied to query parameters and
        // `style: cookie` did not exist. Both are invalid in the source document.
        if p.get("in").and_then(Value::as_str) != Some("query") && p.remove("allowReserved").is_some() {
            self.diags.error(
                join(ptr, "allowReserved"),
                "`allowReserved` is only allowed on query parameters before OpenAPI 3.2",
            );
        }
        if p.get("style").and_then(Value::as_str) == Some("cookie") {
            self.diags.error(join(ptr, "style"), "`style: cookie` is new in OpenAPI 3.2");
        }
    }
}

/// Keywords that only describe a value. Beside a `$ref` they change nothing of its type.
const ANNOTATIONS: [&str; 9] =
    ["title", "description", "example", "examples", "deprecated", "readOnly", "writeOnly", "default", "$comment"];

/// Rewrites `allOf: [{$ref: X}]` as `$ref: X` when every other keyword, of the schema or of another member, only
/// annotates: an `allOf` of one schema is that schema. The annotations of the members move beside the `$ref`, the
/// schema's own first. So the value has the type of `X` and keeps its description. A component stays as it is: there
/// `allOf: [$ref]` also says that it extends `X` for a `discriminator`.
fn lone_ref(s: &mut Obj, ptr: &str) {
    let annotates = |o: &Obj, beside: &str| {
        o.keys().all(|k| k == beside || ANNOTATIONS.contains(&k.as_str()) || k.starts_with("x-"))
    };
    let component = ptr.strip_prefix("/components/schemas/").is_some_and(|name| !name.contains('/'));
    let Some(Value::Array(members)) = s.get("allOf") else { return };
    let refs = members.iter().filter(|m| m.as_object().is_some_and(|m| m.contains_key("$ref"))).count();
    let fits = |m: &Value| m.as_object().is_some_and(|m| annotates(m, "$ref"));
    if component || refs != 1 || !members.iter().all(fits) || !annotates(s, "allOf") {
        return;
    }
    let Some(Value::Array(members)) = s.remove("allOf") else { return };
    for (key, value) in
        members.into_iter().filter_map(|m| if let Value::Object(m) = m { Some(m) } else { None }).flatten()
    {
        s.entry(key).or_insert(value);
    }
}

/// Repair invalid shapes that are common in real-world specs with a warning each.
/// Every document passes through this step whatever its source version.
/// `older` tells whether a JSON Schema draft before 2020-12 governs the schema.
fn repair(s: &mut Obj, ptr: &str, older: bool, diags: &mut Diagnostics) {
    lone_ref(s, ptr);
    // `nullable` is OpenAPI 3.0 only. In 3.1 and later it is an unknown keyword: `null` is not allowed. Generators
    // that emit 3.1 keep writing it, so the generated type rejecting `null` comes as a surprise.
    if s.get("nullable") == Some(&Value::Bool(true)) {
        diags.warning(
            join(ptr, "nullable"),
            "`nullable` is not an OpenAPI 3.1 keyword and has no effect. Add \"null\" to `type` to allow null",
        );
    }
    let types: Vec<&Value> = match s.get("type") {
        Some(Value::Array(ts)) => ts.iter().collect(),
        Some(t) => vec![t],
        None => vec![],
    };
    if types.iter().any(|t| t.is_null()) {
        let fix = "write the string `\"null\"`, or remove `type` to allow any value";
        diags.error(join(ptr, "type"), format!("`type` has the JSON value `null`: {fix}"));
    } else if types.iter().any(|t| t.as_str() == Some("file")) {
        // Swagger 2.0 only. The upgrade of a 2.0 file has already rewritten it.
        diags.error(join(ptr, "type"), "`type: file` is Swagger 2.0 only: write `type: string, format: binary`");
    } else if types.iter().any(|t| !t.as_str().is_some_and(|t| TYPE_NAMES.contains(&t))) {
        diags.error(join(ptr, "type"), format!("unknown type {}: use one of {}", s["type"], TYPE_NAMES.join(", ")));
    }
    // Up to 2019-09 an array of schemas in `items` checks the items by position, as `prefixItems` does in 2020-12.
    if matches!(s.get("items"), Some(Value::Array(_))) {
        if older {
            if let Some(items) = s.remove("items") {
                s.entry("prefixItems").or_insert(items);
            }
        } else {
            diags.error(
                join(ptr, "items"),
                "`items` must be one schema: write `items: {anyOf: [...]}` for any of these schemas, or `prefixItems` \
                 for one schema per position",
            );
        }
    }
    // Up to 2019-09 `additionalItems` constrains the items after the
    // positional ones. That is `items` in 2020-12. Next to a schema-form `items` it was
    // ignored. So it is dropped.
    if let Some(extra) = s.remove("additionalItems")
        && s.contains_key("prefixItems")
        && !s.contains_key("items")
    {
        s.insert("items".into(), extra);
    }
    // Draft 7 `dependencies`, which 2019-09 split: a list of names is `dependentRequired`, a schema `dependentSchemas`.
    if let Some(Value::Object(deps)) = s.remove("dependencies") {
        diags.warning(
            join(ptr, "dependencies"),
            "`dependencies` is JSON Schema draft 7 or older: it is read as `dependentRequired` and \
             `dependentSchemas`. Write those instead",
        );
        for (name, dep) in deps {
            let key = if dep.is_array() { "dependentRequired" } else { "dependentSchemas" };
            if let Value::Object(m) = s.entry(key).or_insert_with(|| json!({})) {
                m.entry(name).or_insert(dep);
            }
        }
    }
    // Draft-04 boolean `exclusiveMinimum` / `exclusiveMaximum` mean nothing in
    // 2020-12 but still show up in 3.1 and 3.2 documents.
    for (key, bound) in [("exclusiveMinimum", "minimum"), ("exclusiveMaximum", "maximum")] {
        if s.get(key).is_some_and(Value::is_boolean) {
            diags.warning(
                join(ptr, key),
                format!(
                    "a boolean `{key}` is OpenAPI 3.0: it is read as the number of `{bound}` that it qualifies. Write \
                     that number in `{key}`"
                ),
            );
        }
    }
    super::v30_to_v31::exclusive(s, "exclusiveMinimum", "minimum");
    super::v30_to_v31::exclusive(s, "exclusiveMaximum", "maximum");
    // Keywords that must be arrays but are written as maps: use the values.
    for key in ["allOf", "anyOf", "oneOf", "examples"] {
        if let Some(Value::Object(m)) = s.get(key) {
            diags.warning(
                join(ptr, key),
                format!("`{key}` must be an array, found an object: its values are used. Write them as an array"),
            );
            let values: Vec<Value> = m.values().cloned().collect();
            s.insert(key.into(), Value::Array(values));
        }
    }
}

/// Returns true when `prop` is provably not required. Unknown (a `$ref` in `allOf`) counts as required.
fn discriminator_maybe_optional(s: &Obj, prop: &str) -> bool {
    let requires = |o: &Obj| {
        o.get("required").and_then(Value::as_array).is_some_and(|r| r.iter().any(|v| v.as_str() == Some(prop)))
    };
    if requires(s) {
        return false;
    }
    if let Some(all) = s.get("allOf").and_then(Value::as_array) {
        for m in all.iter().filter_map(Value::as_object) {
            if m.contains_key("$ref") || requires(m) {
                return false;
            }
        }
    }
    // What a oneOf/anyOf requires is up to its variants: a ref may require it, an inline one shows whether it does.
    let variants: Vec<&Value> =
        ["oneOf", "anyOf"].iter().filter_map(|k| s.get(*k).and_then(Value::as_array)).flatten().collect();
    let has_ref_variants = variants.iter().any(|v| v.get("$ref").is_some());
    let all_require = !variants.is_empty() && variants.iter().all(|v| v.as_object().is_some_and(requires));
    !has_ref_variants && !all_require
}

fn collect_op_tags(root: &Obj, out: &mut BTreeSet<String>) {
    fn ops(v: &Value, out: &mut BTreeSet<String>) {
        let Some(item) = v.as_object() else { return };
        for (k, op) in item {
            let candidates: Vec<&Value> = if k == "additionalOperations" {
                op.as_object().map(|m| m.values().collect()).unwrap_or_default()
            } else {
                vec![op]
            };
            for op in candidates {
                if let Some(tags) = op.get("tags").and_then(Value::as_array) {
                    out.extend(json::strs(tags).map(String::from));
                }
            }
        }
    }
    for key in ["paths", "webhooks"] {
        if let Some(m) = root.get(key).and_then(Value::as_object) {
            m.values().for_each(|item| ops(item, out));
        }
    }
}

/// Turns `x-tagGroups: [{name, tags: [..]}]` into parent tags. Bails out (changes
/// nothing) on any ambiguity. The extension is kept.
fn tag_groups(root: &mut Obj, op_tags: &BTreeSet<String>) {
    let Some(Value::Array(groups)) = root.get("x-tagGroups") else { return };
    if groups.is_empty() {
        return;
    }
    let tags: Vec<Value> = match root.get("tags") {
        None => vec![],
        Some(Value::Array(t)) => t.clone(),
        Some(_) => return,
    };
    if !tags.iter().all(|t| t.get("name").and_then(Value::as_str).is_some()) {
        return;
    }
    let name_of = |t: &Value| t["name"].as_str().unwrap_or_default().to_owned();
    let existing: Vec<String> = tags.iter().map(name_of).collect();
    let mut parents: Vec<(String, Vec<String>)> = vec![];
    let mut children = BTreeSet::new();
    for g in groups {
        let Some(g) = g.as_object() else { return };
        let Some(name) = g.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else { return };
        let Some(members) = g.get("tags").and_then(Value::as_array) else { return };
        if g.keys().any(|k| k != "name" && k != "tags")
            || parents.iter().any(|(p, _)| p == name)
            || existing.iter().any(|e| e == name)
            || op_tags.contains(name)
        {
            return;
        }
        let mut names = vec![];
        for m in members {
            let Some(m) = m.as_str() else { return };
            let already_parented = tags.iter().any(|t| t["name"] == m && t.get("parent").is_some());
            if !children.insert(m.to_owned()) || already_parented {
                return;
            }
            names.push(m.to_owned());
        }
        parents.push((name.to_owned(), names));
    }
    if parents.iter().any(|(p, _)| children.contains(p)) {
        return;
    }
    let mut out: Vec<Value> = vec![];
    for (parent, members) in &parents {
        out.push(json!({"name": parent}));
        for m in members {
            let mut tag = tags.iter().find(|t| t["name"] == m.as_str()).cloned().unwrap_or_else(|| json!({"name": m}));
            tag["parent"] = json!(parent);
            out.push(tag);
        }
    }
    out.extend(tags.into_iter().filter(|t| !children.contains(&name_of(t))));
    root.insert("tags".into(), Value::Array(out));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(doc: Value) -> (Value, Diagnostics) {
        let mut d = Diagnostics::default();
        (upgrade(doc, &mut d), d)
    }

    fn repaired(schemas: &Value) -> (Value, Diagnostics) {
        let mut d = Diagnostics::default();
        let doc = repair_all(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}), &mut d);
        (doc["components"]["schemas"].clone(), d)
    }

    /// A 3.2 discriminator whose property a branch may leave out needs `defaultMapping`.
    #[test]
    fn an_optional_discriminator_needs_a_default_mapping() {
        let union = |discriminator: Value| {
            json!({"Item": {"oneOf": [{"type": "object", "properties": {"kind": {"type": "string"}}}], "discriminator": discriminator},
                "Other": {"type": "object"}})
        };
        let (_, missing) = repaired(&union(json!({"propertyName": "kind"})));
        assert_eq!(missing.iter().count(), 1, "{missing:?}");
        let (_, given) =
            repaired(&union(json!({"propertyName": "kind", "defaultMapping": "#/components/schemas/Other"})));
        assert_eq!(given.iter().count(), 0, "{given:?}");
    }

    /// An inline `allOf` of one `$ref` and annotations is that `$ref`. A component, two references or a member with
    /// keywords of its own stay as written.
    #[test]
    fn only_an_inline_lone_ref_is_unwrapped() {
        let to = |n: &str| json!({"$ref": format!("#/components/schemas/{n}")});
        let lone = json!({"allOf": [to("Sku")]});
        let two = json!({"allOf": [to("Sku"), to("Price")]});
        let own = json!({"allOf": [to("Sku"), {"properties": {"note": {"type": "string"}}}]});
        let (out, _) = repaired(&json!({
            "Sku": {"type": "string"}, "Price": {"type": "number"}, "Alias": lone,
            "Line": {"type": "object", "properties": {"sku": lone, "both": two, "noted": own}}
        }));
        assert_eq!(out["Alias"], lone, "a component keeps its `allOf`");
        let props = &out["Line"]["properties"];
        assert_eq!((&props["sku"], &props["both"], &props["noted"]), (&to("Sku"), &two, &own));
    }

    /// Every registered `x-oai-*` extension that a 3.1 document can carry on the object that the registry names.
    #[test]
    fn nullable_in_a_3_1_document_is_reported_and_has_no_effect() {
        let (doc, d) = up(json!({
            "openapi": "3.1.0",
            "components": {"schemas": {"Page": {"properties": {"iterator": {"type": "string", "nullable": true}}}}}
        }));
        let warned: Vec<&str> = d.iter().map(|x| x.pointer.as_str()).collect();
        assert_eq!(warned, ["/components/schemas/Page/properties/iterator/nullable"]);
        assert_eq!(doc["components"]["schemas"]["Page"]["properties"]["iterator"]["type"], "string");
    }

    /// `type: null` is the JSON value, not the type name: the message says so instead of listing `null` as a choice.
    #[test]
    fn a_type_of_the_json_value_null_says_to_write_the_string() {
        let (_, d) = up(json!({"openapi": "3.1.0", "components": {"schemas": {"S": {"type": null}}}}));
        let messages: Vec<&str> = d.iter().map(|x| x.message.as_str()).collect();
        assert_eq!(
            messages,
            ["`type` has the JSON value `null`: write the string `\"null\"`, or remove `type` to allow any value"]
        );
    }

    /// A `type` list is checked as a single `type` is: `file` and an unknown name are errors, and a list of known names
    /// stays without a word.
    #[test]
    fn a_type_list_is_checked_like_one_type() {
        let (doc, d) = up(json!({"openapi": "3.1.0", "components": {"schemas": {
            "F": {"type": ["file", "null"]},
            "K": {"type": ["string", "null"]},
            "U": {"type": ["string", "application/json"]},
        }}}));
        let errors: Vec<String> = d.iter().map(|x| format!("{:?} {} {}", x.level, x.pointer, x.message)).collect();
        assert_eq!(
            errors,
            [
                "Error /components/schemas/F/type `type: file` is Swagger 2.0 only: write `type: string, format: binary`",
                "Error /components/schemas/U/type unknown type [\"string\",\"application/json\"]: use one of null, \
                 boolean, object, array, number, integer, string",
            ]
        );
        assert_eq!(doc["components"]["schemas"]["F"], json!({"type": ["file", "null"]}));
    }

    /// Up to JSON Schema 2019-09 an array of schemas in `items` is a tuple. Under the dialect of OpenAPI it is
    /// invalid, so generation stops at it instead of reading it as one of two meanings.
    #[test]
    fn array_form_items_is_a_tuple_only_under_an_older_draft() {
        let pair = json!([{"type": "string"}, {"type": "integer"}]);
        let draft07 = "http://json-schema.org/draft-07/schema#";
        let (doc, d) = up(json!({"openapi": "3.1.0", "components": {"schemas": {
            "Plain": {"type": "array", "items": pair},
            "Old": {"$schema": draft07, "properties": {"pair": {"type": "array", "items": pair}}},
            "Back": {"$schema": draft07, "properties": {"pair": {
                "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "array", "items": pair
            }}},
        }}}));
        let errors: Vec<String> = d.iter().map(|x| format!("{:?} {}", x.level, x.pointer)).collect();
        assert_eq!(
            errors,
            ["Error /components/schemas/Plain/items", "Error /components/schemas/Back/properties/pair/items"]
        );
        assert_eq!(doc["components"]["schemas"]["Old"]["properties"]["pair"]["prefixItems"], pair);
        let (doc, d) = up(json!({"openapi": "3.1.0", "jsonSchemaDialect": draft07, "components": {"schemas": {
            "Root": {"type": "array", "items": pair},
        }}}));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(doc["components"]["schemas"]["Root"]["prefixItems"], pair);
    }

    #[test]
    fn registered_extensions_become_their_fields() {
        let (doc, d) = up(json!({
            "openapi": "3.1.1", "x-oai-$self": "https://example.com/api",
            "servers": [{"url": "https://a", "x-oai-name": "prod"}],
            "paths": {"/docs/{id}": {
                "x-oai-additionalOperations": {"LINK": {"responses": {"204": {"description": "ok"}}}},
                "get": {"responses": {"200": {"description": "ok", "x-oai-summary": "Found", "content": {
                    "text/event-stream": {"x-oai-itemSchema": {"type": "object"}},
                    "multipart/mixed": {
                        "schema": {"type": "array"},
                        "x-oai-prefixEncoding": [{"contentType": "application/json"}],
                        "x-oai-itemEncoding": {"contentType": "multipart/mixed", "x-oai-encoding": {"a": {"contentType": "text/plain"}}},
                        "examples": {"one": {"x-oai-dataValue": [1], "x-oai-serializedValue": "1"}}
                    }
                }}}}
            }},
            "components": {
                "schemas": {"Odd": {"type": "object", "properties": {"x-oai-name": {"type": "string"}}}},
                "securitySchemes": {"tv": {"type": "oauth2", "x-oai-deprecated": true, "flows": {
                    "x-oai-deviceAuthorization": {"x-oai-deviceAuthorizationUrl": "https://d", "tokenUrl": "https://t", "scopes": {}}
                }}}
            }
        }));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(doc["$self"], "https://example.com/api");
        assert_eq!(doc["servers"][0]["name"], "prod");
        let item = &doc["paths"]["/docs/{id}"];
        assert!(item["additionalOperations"]["LINK"].is_object());
        let ok = &item["get"]["responses"]["200"];
        assert_eq!(ok["summary"], "Found");
        assert_eq!(ok["content"]["text/event-stream"]["itemSchema"], json!({"type": "object"}));
        let mixed = &ok["content"]["multipart/mixed"];
        assert_eq!(mixed["prefixEncoding"][0]["contentType"], "application/json");
        assert_eq!(mixed["itemEncoding"]["encoding"]["a"]["contentType"], "text/plain");
        assert_eq!(mixed["examples"]["one"], json!({"dataValue": [1], "serializedValue": "1"}));
        let tv = &doc["components"]["securitySchemes"]["tv"];
        assert_eq!(tv["deprecated"], true);
        assert_eq!(tv["flows"]["deviceAuthorization"]["deviceAuthorizationUrl"], "https://d");
        // A property named like an extension is a property and not an extension.
        assert!(doc["components"]["schemas"]["Odd"]["properties"]["x-oai-name"].is_object());
    }

    #[test]
    fn a_native_field_wins_over_its_extension() {
        let (doc, d) =
            up(json!({"openapi": "3.1.1", "servers": [{"url": "https://a", "name": "real", "x-oai-name": "ext"}]}));
        assert_eq!(doc["servers"][0], json!({"url": "https://a", "name": "real"}));
        let warned: Vec<String> = d.iter().map(|x| format!("{} {}", x.pointer, x.message)).collect();
        assert_eq!(warned, ["/servers/0/x-oai-name `x-oai-name` is dropped: `name` is set too. Remove `x-oai-name`"]);
    }

    #[test]
    fn xml_flags_become_node_type() {
        let (doc, _) = up(json!({"openapi": "3.1.0", "components": {"schemas": {
            "A": {"xml": {"attribute": true}}, "B": {"xml": {"wrapped": true, "name": "b"}}, "C": {"xml": {"wrapped": false}}
        }}}));
        let s = &doc["components"]["schemas"];
        assert_eq!(s["A"]["xml"], json!({"nodeType": "attribute"}));
        assert_eq!(s["B"]["xml"], json!({"name": "b", "nodeType": "element"}));
        assert_eq!(s["C"]["xml"], json!({}));
        assert_eq!(doc["openapi"], "3.2.0");
    }

    #[test]
    fn inactive_allow_reserved_is_dropped() {
        let (doc, _) = up(json!({"openapi": "3.1.0", "paths": {"/a/{p}": {"parameters": [
            {"name": "p", "in": "path", "allowReserved": true},
            {"name": "q", "in": "query", "allowReserved": true}
        ]}}}));
        let ps = &doc["paths"]["/a/{p}"]["parameters"];
        assert!(ps[0].get("allowReserved").is_none());
        assert_eq!(ps[1]["allowReserved"], true);
    }

    #[test]
    fn optional_discriminator_warns() {
        let (_, d) = up(json!({"openapi": "3.1.0", "components": {"schemas": {"Product": {
            "properties": {"kind": {"type": "string"}},
            "oneOf": [{"properties": {"a": {}}}, {"properties": {"b": {}}}],
            "discriminator": {"propertyName": "kind"}
        }}}}));
        assert_eq!(d.0.len(), 1);
        assert_eq!(d.0[0].pointer, "/components/schemas/Product/discriminator");
    }

    #[test]
    fn tag_groups_become_parents() {
        let (doc, _) = up(json!({
            "openapi": "3.1.0",
            "tags": [{"name": "jars", "description": "Jars"}, {"name": "misc"}],
            "x-tagGroups": [{"name": "Catalog", "tags": ["jars", "candles"]}],
            "paths": {"/c": {"get": {"tags": ["jars"]}}}
        }));
        assert_eq!(
            doc["tags"],
            json!([
                {"name": "Catalog"},
                {"name": "jars", "description": "Jars", "parent": "Catalog"},
                {"name": "candles", "parent": "Catalog"},
                {"name": "misc"}
            ])
        );
        assert!(doc.get("x-tagGroups").is_some());
    }

    /// A group that cannot become a parent leaves the tags as they are: it has a key of its own, it refers to an
    /// operation's tag, or a member has a parent already.
    #[test]
    fn unsafe_tag_groups_change_nothing() {
        let cases = [
            (json!([{"name": "jars"}]), json!([{"name": "A", "tags": ["jars"], "x-icon": "a"}])),
            (json!([{"name": "jars"}]), json!([{"name": "used", "tags": ["jars"]}])),
            (json!([{"name": "jars", "parent": "misc"}, {"name": "misc"}]), json!([{"name": "A", "tags": ["jars"]}])),
            (
                json!([{"name": "a"}, {"name": "b"}]),
                json!([{"name": "A", "tags": ["a"]}, {"name": "A", "tags": ["b"]}]),
            ),
            (json!([{"name": "a"}, {"name": "A"}]), json!([{"name": "A", "tags": ["a"]}])),
        ];
        for (tags, groups) in cases {
            let input = json!({"openapi": "3.1.0", "tags": tags, "x-tagGroups": groups,
                "paths": {"/c": {"get": {"tags": ["used"]}}}});
            let (doc, _) = up(input.clone());
            assert_eq!(doc["tags"], input["tags"], "{groups}");
        }
    }

    /// `attribute` alone, or `wrapped` alone, is no conflict: only both together warn.
    #[test]
    fn one_of_attribute_and_wrapped_is_no_conflict() {
        for xml in [json!({"attribute": true}), json!({"wrapped": true})] {
            let (_, d) =
                up(json!({"openapi": "3.1.0", "components": {"schemas": {"A": {"type": "string", "xml": xml}}}}));
            assert!(d.is_empty(), "{xml}: {d:?}");
        }
    }

    #[test]
    fn ambiguous_tag_groups_change_nothing() {
        let input = json!({
            "openapi": "3.1.0",
            "tags": [{"name": "jars"}],
            "x-tagGroups": [{"name": "A", "tags": ["jars"]}, {"name": "B", "tags": ["jars"]}]
        });
        let (doc, _) = up(input.clone());
        assert_eq!(doc["tags"], input["tags"]);
    }
}
