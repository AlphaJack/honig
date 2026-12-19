//! | OpenAPI 3.1 | OpenAPI 3.2 |
//! | --- | --- |
//! | Array-form `items` under a `$schema` of JSON Schema 2019-09 or older | `prefixItems` |
//! | `dependencies` (JSON Schema draft 7 and older) | `dependentRequired` and `dependentSchemas` |
//! | A keyword beside `$ref` that applies to the value (JSON Schema draft 6 and 7) | Removed |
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

use super::{Move, Moves};
use crate::diag::Diagnostics;
use crate::json;
use crate::json::{Category, Fields, Keyword, Member, Pointer, join};
use crate::spec::{OLDER_DRAFTS, TYPE_NAMES, dialect_id};
use crate::walk::{self, Obj, Visit};

/// Returns `doc` as a 3.2 document, with the values that moved.
pub(super) fn upgrade(mut doc: Value, diags: &mut Diagnostics) -> (Value, Vec<Move>) {
    let drafts = Drafts::new(&doc);
    let mut migrate = Migrate { diags, drafts, moves: Moves::default() };
    walk::walk(&mut doc, &mut migrate);
    let Migrate { diags, mut moves, .. } = migrate;
    if let Some(root) = doc.as_object_mut() {
        super::extensions::promote(root, &[("x-oai-$self", Member::SelfUri)], &Pointer::root(), diags, &mut moves);
        let mut op_tags = BTreeSet::new();
        collect_op_tags(root, &mut op_tags);
        tag_groups(root, &op_tags);
        root.insert(Member::OpenApi.as_str().into(), json!("3.2.0"));
    }
    (doc, moves.0)
}

struct Migrate<'a> {
    diags: &'a mut Diagnostics,
    drafts: Drafts,
    moves: Moves,
}

/// Tells which schemas a JSON Schema draft before 2020-12 governs. The walk visits a schema before its subschemas.
struct Drafts {
    /// The pointer of each `$schema` seen so far, and the older draft that it names.
    scopes: Vec<(Pointer, Option<&'static str>)>,
    /// The older draft that `jsonSchemaDialect` names.
    root: Option<&'static str>,
}

impl Drafts {
    fn new(doc: &Value) -> Self {
        let root = doc.keyword(Member::JsonSchemaDialect).and_then(Value::as_str).and_then(older_draft);
        Self { scopes: vec![], root }
    }

    /// Returns the older draft that the nearest `$schema` of `s`, its own or an enclosing one, names.
    fn older(&mut self, s: &Obj, ptr: &Pointer) -> Option<&'static str> {
        if let Some(uri) = s.keyword(Keyword::MetaSchema).and_then(Value::as_str) {
            self.scopes.push((ptr.clone(), older_draft(uri)));
        }
        self.scopes.iter().rev().find(|(at, _)| ptr.starts_with(at)).map_or(self.root, |(_, older)| *older)
    }
}

fn older_draft(uri: &str) -> Option<&'static str> {
    let id = dialect_id(uri);
    OLDER_DRAFTS.into_iter().find(|d| *d == id)
}

/// Runs only the repairs, and returns the values that moved. Used for documents that are already 3.2.
pub(super) fn repair_all(mut doc: Value, diags: &mut Diagnostics) -> (Value, Vec<Move>) {
    struct Repair<'a>(&'a mut Diagnostics, Drafts, Moves);
    impl Visit for Repair<'_> {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            let older = self.1.older(s, ptr);
            repair(s, ptr, older, self.0, &mut self.2);
            // A MUST in 3.2. For upgraded documents it gets a warning and is not checked.
            if let Some(Value::Object(d)) = s.keyword(Keyword::Discriminator)
                && !d.has(Member::DefaultMapping)
                && let Some(prop) = d.keyword(Member::PropertyName).and_then(Value::as_str)
                && discriminator_maybe_optional(s, prop)
            {
                self.0.error(
                    join(ptr, Keyword::Discriminator.as_str()),
                    format!("discriminator property `{prop}` is optional, so `defaultMapping` is required"),
                );
            }
        }
    }
    let mut repair = Repair(diags, Drafts::new(&doc), Moves::default());
    walk::walk(&mut doc, &mut repair);
    (doc, repair.2.0)
}

impl Visit for Migrate<'_> {
    fn path_item(&mut self, item: &mut Obj, ptr: &Pointer) {
        // Before the walker visits operations. So the promoted ones are migrated too.
        super::extensions::promote(
            item,
            &[("x-oai-additionalOperations", Member::AdditionalOperations)],
            ptr,
            self.diags,
            &mut self.moves,
        );
    }

    fn media_type(&mut self, m: &mut Obj, ptr: &Pointer) {
        let pairs = [
            ("x-oai-itemSchema", Member::ItemSchema),
            ("x-oai-itemEncoding", Member::ItemEncoding),
            ("x-oai-prefixEncoding", Member::PrefixEncoding),
        ];
        super::extensions::promote(m, &pairs, ptr, self.diags, &mut self.moves);
    }

    fn encoding(&mut self, e: &mut Obj, ptr: &Pointer) {
        let pairs = [("x-oai-encoding", Member::Encoding), ("x-oai-itemEncoding", Member::ItemEncoding)];
        super::extensions::promote(e, &pairs, ptr, self.diags, &mut self.moves);
    }

    fn example(&mut self, e: &mut Obj, ptr: &Pointer) {
        let pairs = [("x-oai-dataValue", Member::DataValue), ("x-oai-serializedValue", Member::SerializedValue)];
        super::extensions::promote(e, &pairs, ptr, self.diags, &mut self.moves);
    }

    fn server(&mut self, s: &mut Obj, ptr: &Pointer) {
        super::extensions::promote(s, &[("x-oai-name", Member::Name)], ptr, self.diags, &mut self.moves);
    }

    fn response(&mut self, r: &mut Obj, ptr: &Pointer) {
        super::extensions::promote(r, &[("x-oai-summary", Member::Summary)], ptr, self.diags, &mut self.moves);
    }

    fn security_scheme(&mut self, s: &mut Obj, ptr: &Pointer) {
        super::extensions::promote(s, &[("x-oai-deprecated", Member::Deprecated)], ptr, self.diags, &mut self.moves);
        let Some(Value::Object(flows)) = s.get_mut(Member::Flows.as_str()) else { return };
        let at = join(ptr, Member::Flows.as_str());
        super::extensions::promote(
            flows,
            &[("x-oai-deviceAuthorization", Member::DeviceAuthorization)],
            &at,
            self.diags,
            &mut self.moves,
        );
        for (name, flow) in flows.iter_mut() {
            if let Value::Object(flow) = flow {
                let pairs = [("x-oai-deviceAuthorizationUrl", Member::DeviceAuthorizationUrl)];
                super::extensions::promote(flow, &pairs, &join(&at, name), self.diags, &mut self.moves);
            }
        }
    }

    fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
        let older = self.drafts.older(s, ptr);
        repair(s, ptr, older, self.diags, &mut self.moves);
        if let Some(Value::Object(xml)) = s.get_mut(Keyword::Xml.as_str()) {
            let attribute = xml.remove(Member::Attribute.as_str()) == Some(Value::Bool(true));
            let wrapped = xml.remove(Member::Wrapped.as_str()) == Some(Value::Bool(true));
            if attribute && wrapped {
                self.diags.warning(
                    join(ptr, Keyword::Xml.as_str()),
                    "`wrapped` and `attribute` cannot both be true: `attribute` is used. Remove `wrapped`",
                );
            }
            if !xml.has(Member::NodeType) {
                if attribute {
                    xml.insert(Member::NodeType.as_str().into(), json!("attribute"));
                } else if wrapped {
                    xml.insert(Member::NodeType.as_str().into(), json!("element"));
                }
            }
        }
        if let Some(Value::Object(d)) = s.keyword(Keyword::Discriminator)
            && !d.has(Member::DefaultMapping)
            && let Some(prop) = d.keyword(Member::PropertyName).and_then(Value::as_str)
            && discriminator_maybe_optional(s, prop)
        {
            self.diags.warning(
                join(ptr, Keyword::Discriminator.as_str()),
                format!(
                    "discriminator property `{prop}` is optional and has no `defaultMapping`: values without it fall \
                     back to an untyped variant. Add it to `required` or set `defaultMapping`"
                ),
            );
        }
    }

    fn parameter(&mut self, p: &mut Obj, ptr: &Pointer) {
        // Before 3.2 `allowReserved` only applied to query parameters and
        // `style: cookie` did not exist. Both are invalid in the source document.
        if p.keyword(Member::In).and_then(Value::as_str) != Some("query")
            && p.remove(Member::AllowReserved.as_str()).is_some()
        {
            self.diags.error(
                join(ptr, Member::AllowReserved.as_str()),
                "`allowReserved` is only allowed on query parameters before OpenAPI 3.2",
            );
        }
        if p.keyword(Member::Style).and_then(Value::as_str) == Some("cookie") {
            self.diags.error(join(ptr, Member::Style.as_str()), "`style: cookie` is new in OpenAPI 3.2");
        }
    }
}

/// Rewrites `allOf: [{$ref: X}]` as `$ref: X` when every other keyword, of the schema or of another member, only
/// annotates: an `allOf` of one schema is that schema. The annotations of the members move beside the `$ref`, the
/// schema's own first. So the value has the type of `X` and keeps its description. A component stays as it is: there
/// `allOf: [$ref]` also says that it extends `X` for a `discriminator`.
fn lone_ref(s: &mut Obj, ptr: &Pointer, moves: &mut Moves) {
    let annotates = |o: &Obj, beside: Keyword| {
        o.keys()
            .all(|k| Keyword::of(k).is_some_and(|k| k == beside || k.is(Category::Annotation)) || k.starts_with("x-"))
    };
    let component = ptr.component_key(Member::Schemas).is_some();
    let Some(Value::Array(members)) = s.keyword(Keyword::AllOf) else { return };
    let refs = members.iter().filter(|m| m.as_object().is_some_and(|m| m.has(Keyword::Ref))).count();
    let fits = |m: &Value| m.as_object().is_some_and(|m| annotates(m, Keyword::Ref));
    if component || refs != 1 || !members.iter().all(fits) || !annotates(s, Keyword::AllOf) {
        return;
    }
    let Some(Value::Array(members)) = s.remove(Keyword::AllOf.as_str()) else { return };
    let all_of = join(ptr, Keyword::AllOf.as_str());
    for (i, member) in members.into_iter().enumerate() {
        let Value::Object(member) = member else { continue };
        let at = join(&all_of, &i.to_string());
        for (key, value) in member {
            if !s.contains_key(&key) {
                moves.push(&join(&at, &key), join(ptr, &key));
                s.insert(key, value);
            }
        }
    }
}

/// Reports a `type` that is `null`, Swagger 2.0 `file` or no JSON Schema type.
fn check_types(s: &Obj, ptr: &Pointer, diags: &mut Diagnostics) {
    let types: Vec<&Value> = match s.keyword(Keyword::Type) {
        Some(Value::Array(ts)) => ts.iter().collect(),
        Some(t) => vec![t],
        None => vec![],
    };
    if types.iter().any(|t| t.is_null()) {
        let fix = "write the string `\"null\"`, or remove `type` to allow any value";
        diags.error(join(ptr, Keyword::Type.as_str()), format!("`type` has the JSON value `null`: {fix}"));
    } else if types.iter().any(|t| t.as_str() == Some("file")) {
        // Swagger 2.0 only. The upgrade of a 2.0 file has already rewritten it.
        diags.error(
            join(ptr, Keyword::Type.as_str()),
            "`type: file` is Swagger 2.0 only: write `type: string, format: binary`",
        );
    } else if types.iter().any(|t| !t.as_str().is_some_and(|t| TYPE_NAMES.contains(&t))) {
        diags.error(
            join(ptr, Keyword::Type.as_str()),
            format!("unknown type {}: use one of {}", s[Keyword::Type.as_str()], TYPE_NAMES.join(", ")),
        );
    }
}

/// Removes the keywords beside `$ref` that apply to the value in a draft 6 or 7 schema, with a warning for each. Draft 6
/// and 7: "All other properties in a "$ref" object MUST be ignored" (draft-handrews-json-schema-01 section 8.3). 2019-09
/// applies them beside the reference.
fn ignore_ref_siblings(s: &mut Obj, ptr: &Pointer, older: Option<&str>, diags: &mut Diagnostics) {
    if s.has(Keyword::Ref)
        && matches!(older, Some("json-schema.org/draft-07/schema" | "json-schema.org/draft-06/schema"))
    {
        let applied: Vec<String> = s
            .keys()
            .filter(|k| {
                !k.starts_with("x-") && Keyword::of(k).is_none_or(|k| k != Keyword::Ref && !k.is(Category::Unapplied))
            })
            .cloned()
            .collect();
        for key in applied {
            s.remove(&key);
            diags.warning(
                join(ptr, &key),
                format!("`{key}` beside `$ref` is ignored in JSON Schema draft 7 and older: move both into an `allOf`"),
            );
        }
    }
}

/// Repair invalid shapes that are common in real-world specs with a warning each.
/// Every document passes through this step whatever its source version.
/// `older` is the JSON Schema draft before 2020-12 that governs the schema.
fn repair(s: &mut Obj, ptr: &Pointer, older: Option<&str>, diags: &mut Diagnostics, moves: &mut Moves) {
    ignore_ref_siblings(s, ptr, older, diags);
    lone_ref(s, ptr, moves);
    // `nullable` is OpenAPI 3.0 only. In 3.1 and later it is an unknown keyword: `null` is not allowed. Generators
    // that emit 3.1 keep writing it, so the generated type rejecting `null` comes as a surprise.
    if s.keyword(Keyword::Nullable) == Some(&Value::Bool(true)) {
        diags.warning(
            join(ptr, Keyword::Nullable.as_str()),
            "`nullable` is not an OpenAPI 3.1 keyword and has no effect. Add \"null\" to `type` to allow null",
        );
    }
    check_types(s, ptr, diags);
    // Up to 2019-09 an array of schemas in `items` checks the items by position, as `prefixItems` does in 2020-12.
    if matches!(s.keyword(Keyword::Items), Some(Value::Array(_))) {
        if older.is_some() {
            if let Some(items) = s.remove(Keyword::Items.as_str())
                && !s.has(Keyword::PrefixItems)
            {
                s.insert(Keyword::PrefixItems.as_str().into(), items);
                moves.push(&join(ptr, Keyword::Items.as_str()), join(ptr, Keyword::PrefixItems.as_str()));
            }
        } else {
            diags.error(
                join(ptr, Keyword::Items.as_str()),
                "`items` must be one schema: write `items: {anyOf: [...]}` for any of these schemas, or `prefixItems` \
                 for one schema per position",
            );
        }
    }
    // Up to 2019-09 `additionalItems` constrains the items after the
    // positional ones. That is `items` in 2020-12. Next to a schema-form `items` it was
    // ignored. So it is dropped.
    if let Some(extra) = s.remove(Keyword::AdditionalItems.as_str())
        && s.has(Keyword::PrefixItems)
        && !s.has(Keyword::Items)
    {
        s.insert(Keyword::Items.as_str().into(), extra);
        moves.push(&join(ptr, Keyword::AdditionalItems.as_str()), join(ptr, Keyword::Items.as_str()));
    }
    // Draft 7 `dependencies`, which 2019-09 split: a list of names is `dependentRequired`, a schema `dependentSchemas`.
    if let Some(Value::Object(deps)) = s.remove(Keyword::Dependencies.as_str()) {
        diags.warning(
            join(ptr, Keyword::Dependencies.as_str()),
            "`dependencies` is JSON Schema draft 7 or older: it is read as `dependentRequired` and \
             `dependentSchemas`. Write those instead",
        );
        let dependencies = join(ptr, Keyword::Dependencies.as_str());
        for (name, dep) in deps {
            let key = if dep.is_array() { Keyword::DependentRequired } else { Keyword::DependentSchemas };
            if let Value::Object(m) = s.entry(key.as_str()).or_insert_with(|| json!({}))
                && !m.contains_key(&name)
            {
                moves.push(&join(&dependencies, &name), join(&join(ptr, key.as_str()), &name));
                m.insert(name, dep);
            }
        }
    }
    // Draft-04 boolean `exclusiveMinimum` / `exclusiveMaximum` mean nothing in
    // 2020-12 but still show up in 3.1 and 3.2 documents.
    for (key, bound) in [(Keyword::ExclusiveMinimum, Keyword::Minimum), (Keyword::ExclusiveMaximum, Keyword::Maximum)] {
        if s.keyword(key).is_some_and(Value::is_boolean) {
            let (key, bound) = (key.as_str(), bound.as_str());
            diags.warning(
                join(ptr, key),
                format!(
                    "a boolean `{key}` is OpenAPI 3.0: it is read as the number of `{bound}` that it qualifies. Write \
                     that number in `{key}`"
                ),
            );
        }
        super::v30_to_v31::exclusive(s, key, bound);
    }
    // Keywords that must be arrays but are written as maps: use the values.
    for key in [Keyword::AllOf, Keyword::AnyOf, Keyword::OneOf, Keyword::Examples] {
        let key = key.as_str();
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
        o.keyword(Keyword::Required)
            .and_then(Value::as_array)
            .is_some_and(|r| r.iter().any(|v| v.as_str() == Some(prop)))
    };
    if requires(s) {
        return false;
    }
    if let Some(all) = s.keyword(Keyword::AllOf).and_then(Value::as_array) {
        for m in all.iter().filter_map(Value::as_object) {
            if m.has(Keyword::Ref) || requires(m) {
                return false;
            }
        }
    }
    // What a oneOf/anyOf requires is up to its variants: a ref may require it, an inline one shows whether it does.
    let variants: Vec<&Value> = [Keyword::OneOf, Keyword::AnyOf]
        .into_iter()
        .filter_map(|k| s.keyword(k).and_then(Value::as_array))
        .flatten()
        .collect();
    let has_ref_variants = variants.iter().any(|v| v.keyword(Keyword::Ref).is_some());
    let all_require = !variants.is_empty() && variants.iter().all(|v| v.as_object().is_some_and(requires));
    !has_ref_variants && !all_require
}

fn collect_op_tags(root: &Obj, out: &mut BTreeSet<String>) {
    fn ops(v: &Value, out: &mut BTreeSet<String>) {
        let Some(item) = v.as_object() else { return };
        for (k, op) in item {
            let candidates: Vec<&Value> = if Member::of(k) == Some(Member::AdditionalOperations) {
                op.as_object().map(|m| m.values().collect()).unwrap_or_default()
            } else {
                vec![op]
            };
            for op in candidates {
                if let Some(tags) = op.keyword(Member::Tags).and_then(Value::as_array) {
                    out.extend(json::strs(tags).map(String::from));
                }
            }
        }
    }
    for key in [Member::Paths, Member::Webhooks] {
        if let Some(m) = root.keyword(key).and_then(Value::as_object) {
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
    let tags: Vec<Value> = match root.keyword(Member::Tags) {
        None => vec![],
        Some(Value::Array(t)) => t.clone(),
        Some(_) => return,
    };
    if !tags.iter().all(|t| t.keyword(Member::Name).and_then(Value::as_str).is_some()) {
        return;
    }
    let name_of = |t: &Value| t[Member::Name.as_str()].as_str().unwrap_or_default().to_owned();
    let existing: Vec<String> = tags.iter().map(name_of).collect();
    let mut parents: Vec<(String, Vec<String>)> = vec![];
    let mut children = BTreeSet::new();
    for g in groups {
        let Some(g) = g.as_object() else { return };
        let Some(name) = g.keyword(Member::Name).and_then(Value::as_str).filter(|n| !n.is_empty()) else { return };
        let Some(members) = g.keyword(Member::Tags).and_then(Value::as_array) else { return };
        if g.keys().any(|k| !matches!(Member::of(k), Some(Member::Name | Member::Tags)))
            || parents.iter().any(|(p, _)| p == name)
            || existing.iter().any(|e| e == name)
            || op_tags.contains(name)
        {
            return;
        }
        let mut names = vec![];
        for m in members {
            let Some(m) = m.as_str() else { return };
            let already_parented = tags.iter().any(|t| t[Member::Name.as_str()] == m && t.has(Member::Parent));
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
        out.push(json!({Member::Name.as_str(): parent}));
        for m in members {
            let mut tag = tags
                .iter()
                .find(|t| t[Member::Name.as_str()] == m.as_str())
                .cloned()
                .unwrap_or_else(|| json!({Member::Name.as_str(): m}));
            tag[Member::Parent.as_str()] = json!(parent);
            out.push(tag);
        }
    }
    out.extend(tags.into_iter().filter(|t| !children.contains(&name_of(t))));
    root.insert(Member::Tags.as_str().into(), Value::Array(out));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(doc: Value) -> (Value, Diagnostics) {
        let mut d = Diagnostics::default();
        (upgrade(doc, &mut d).0, d)
    }

    fn repaired(schemas: &Value) -> (Value, Diagnostics) {
        let mut d = Diagnostics::default();
        let (doc, _) = repair_all(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}), &mut d);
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

    /// A `$ref` in `allOf` may require the discriminator property, so it counts as required.
    #[test]
    fn a_ref_in_all_of_may_require_the_discriminator() {
        let optional = |all_of: Value| {
            let item = json!({"allOf": all_of, "oneOf": [{"type": "object"}]});
            discriminator_maybe_optional(item.as_object().unwrap(), "kind")
        };
        assert!(optional(json!([{"type": "object"}])));
        assert!(!optional(json!([{"$ref": "#/components/schemas/Base"}])));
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
        assert_eq!(d.0[0].pointer, Pointer::from_escaped("/components/schemas/Product/discriminator"));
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
