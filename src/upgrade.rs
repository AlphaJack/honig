//! In any version:
//!
//! - A field that must be a boolean, such as `required`, may contain a YAML 1.1 word: `yes`, `no`, `on`, `off`, `y` or
//!   `n`. Honig decodes it as `true` or `false`.
//! - An unknown `type` in a schema is ignored.
//! - A `discriminator` whose property is optional and that has no `defaultMapping` gets a warning. A value without the
//!   property decodes into an untyped variant.

mod extensions;
mod v20_to_v30;
mod v30_to_v31;
mod v31_to_v32;

use std::collections::BTreeSet;

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json::{Doc, Fields, Keyword, Member, Pointer, join, pointer};
use crate::version::Version;

/// A value that an upgrade moved: where it was and where it is.
pub(crate) type Move = (Pointer, Pointer);

/// The values that one upgrade step moved so far.
#[derive(Debug, Default)]
pub(crate) struct Moves(Vec<Move>);

impl Moves {
    /// Records that the value at `from` is now at `to`. A walk moves a schema before its subschemas: `from` is a pointer
    /// into the document as the step left it so far, and is recorded as where the value was before the step.
    pub(crate) fn push(&mut self, from: &Pointer, to: Pointer) {
        let before = moved(from, self.0.iter().map(|(from, to)| (to, from))).unwrap_or_else(|| from.clone());
        self.0.push((before, to));
    }
}

/// Returns `pointer`, into the document that `steps` upgraded, as a pointer into the document as written. `None` when
/// no step moved it.
pub(crate) fn written(pointer: &Pointer, steps: &[Vec<Move>]) -> Option<Pointer> {
    steps.iter().rev().fold(None, |back: Option<Pointer>, moves| {
        let at = back.as_ref().unwrap_or(pointer);
        moved(at, moves.iter().map(|(from, to)| (to, from))).or(back)
    })
}

/// Returns `pointer` moved by the longest of `moves` that it is under. `None` when it is under none.
pub(crate) fn moved<'m>(pointer: &Pointer, moves: impl Iterator<Item = (&'m Pointer, &'m Pointer)>) -> Option<Pointer> {
    let (from, to) = moves.filter(|(from, _)| pointer.starts_with(from)).max_by_key(|(from, _)| from.as_str().len())?;
    Some(to.concat(&Pointer::from_escaped(pointer.as_str().strip_prefix(from.as_str())?)))
}

/// Detects the version from the `swagger` / `openapi` field.
pub(crate) fn detect(value: &Value, diags: &mut Diagnostics) -> Option<Version> {
    let Some(obj) = value.as_object() else {
        diags.error(Pointer::root(), "document root must be an object");
        return None;
    };
    if let Some(s) = obj.keyword(Member::Swagger) {
        return match s.as_str() {
            Some("2.0") => Some(Version::V20),
            _ => {
                diags.error(Pointer::from_escaped("/swagger"), format!("unsupported Swagger version {s}"));
                None
            }
        };
    }
    let Some(v) = obj.keyword(Member::OpenApi) else {
        diags.error(Pointer::root(), "missing `openapi` (or `swagger`) version field");
        return None;
    };
    let Some(v) = v.as_str() else {
        diags.error(Pointer::from_escaped("/openapi"), "`openapi` must be a string like \"3.2.0\"");
        return None;
    };
    let family = v.split('.').take(2).collect::<Vec<_>>().join(".");
    match family.as_str() {
        "3.0" => Some(Version::V30),
        "3.1" => Some(Version::V31),
        "3.2" => Some(Version::V32),
        _ => {
            diags.error(Pointer::from_escaped("/openapi"), format!("unsupported OpenAPI version {v}"));
            None
        }
    }
}

/// Fields the specifications define as booleans.
const BOOLEAN_FIELDS: &[&str] = &[
    Member::Required.as_str(),
    Member::Deprecated.as_str(),
    Member::AllowEmptyValue.as_str(),
    Member::Explode.as_str(),
    Member::AllowReserved.as_str(),
    Keyword::UniqueItems.as_str(),
    Keyword::ReadOnly.as_str(),
    Keyword::WriteOnly.as_str(),
    Keyword::Nullable.as_str(),
    Keyword::ExclusiveMinimum.as_str(),
    Keyword::ExclusiveMaximum.as_str(),
    Member::Attribute.as_str(),
    Member::Wrapped.as_str(),
];

/// Converts YAML 1.1 booleans (`yes`, `no`, `on`, `off`, `y`, `n`) in fields that must be
/// booleans. Documents from YAML 1.1 tools (common for Swagger 2.0) use them.
/// The loader parses YAML 1.2. That keeps them as strings.
fn yaml11_booleans(o: &mut serde_json::Map<String, Value>, ptr: &Pointer, diags: &mut Diagnostics) {
    for key in BOOLEAN_FIELDS {
        let Some(Value::String(s)) = o.get(*key) else { continue };
        let b = match s.to_ascii_lowercase().as_str() {
            "yes" | "y" | "on" => true,
            "no" | "n" | "off" => false,
            _ => continue,
        };
        diags.warning(join(ptr, key), format!("`{s}` is a YAML 1.1 boolean: it is decoded as `{b}`. Write `{b}`"));
        o.insert((*key).into(), Value::Bool(b));
    }
}

/// Applies [`yaml11_booleans`] to every object of the document except data.
fn normalize_booleans(v: &mut Value, diags: &mut Diagnostics) {
    crate::json::each_object_mut(v, &Pointer::root(), "", &mut |o, ptr| yaml11_booleans(o, ptr, diags));
}

/// Replaces each `$ref` into `/paths` with a copy of its target in `original`. The upgrade moves such a target (2.0
/// `responses/200/schema` goes under `content`) or drops it (the siblings of a 3.0 `$ref`). Before 3.1 a `$ref`
/// replaces its whole object, so the copy means the same. `inlining` holds the pointers being copied: a `$ref` back to
/// one of them stays.
fn inline_path_refs(v: &mut Value, original: &Value, inlining: &mut Vec<String>) {
    if let Some(target) = v.keyword(Keyword::Ref).and_then(Value::as_str).and_then(|r| r.strip_prefix('#'))
        && target.starts_with("/paths/")
        && !inlining.iter().any(|t| t == target)
        && let Some(copy) = pointer(original, &Pointer::from_escaped(target))
    {
        let target = target.to_owned();
        *v = copy.clone();
        inlining.push(target);
        inline_path_refs(v, original, inlining);
        inlining.pop();
        return;
    }
    match v {
        Value::Object(m) => m.values_mut().for_each(|c| inline_path_refs(c, original, inlining)),
        Value::Array(a) => a.iter_mut().for_each(|c| inline_path_refs(c, original, inlining)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Upgrades to 3.2, with the values that each step moved. Returns `None` if the document cannot be upgraded.
pub(crate) fn to_v32(value: Value, diags: &mut Diagnostics) -> Option<(Value, Vec<Vec<Move>>)> {
    let mut v = value;
    let source = detect(&v, diags)?;
    normalize_booleans(&mut v, diags);
    if matches!(source, Version::V20 | Version::V30) {
        let original = v.clone();
        inline_path_refs(&mut v, &original, &mut vec![]);
    }
    let mut version = source;
    let mut steps = vec![];
    if version == Version::V32 {
        let moves;
        (v, moves) = v31_to_v32::repair_all(v, diags);
        steps.push(moves);
    }
    while version != Version::V32 {
        (v, version) = match version {
            Version::V20 => {
                let (v30, moves) = v20_to_v30::upgrade(v, diags);
                steps.push(moves);
                (v30, Version::V30)
            }
            Version::V30 => {
                let (v31, moves) = v30_to_v31::upgrade(v, diags);
                steps.push(moves);
                (v31, Version::V31)
            }
            Version::V31 | Version::V32 => {
                let (v32, moves) = v31_to_v32::upgrade(v, diags);
                steps.push(moves);
                (v32, Version::V32)
            }
        };
    }
    crate::validate::enum_type::drop_refused(&mut v, diags);
    crate::validate::default_value::drop_refused(&mut v, source, diags);
    Some((recursive_refs(v, diags), steps))
}

/// Rewrites JSON Schema 2019-09 `$recursiveRef: "#"` as a `$ref` to the schema that it
/// lands on. 2019-09 section 8.2.4.2: when the initial target sets
/// `$recursiveAnchor: true` the reference lands on the *outermost* schema
/// of the dynamic scope that also sets it. [`extend_recursive`] first copies
/// each extended schema into the schema that extends it. So that rule becomes
/// lexical. Then each `$recursiveRef` points at its nearest enclosing schema
/// with `$recursiveAnchor: true` (or `$id`).
fn recursive_refs(mut doc: Value, diags: &mut Diagnostics) -> Value {
    use crate::walk::{self, Obj, Visit};

    /// Pointers of every schema a `$recursiveRef` can land on.
    struct Anchors(Vec<Pointer>);
    impl Visit for Anchors {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            if s.keyword(Keyword::RecursiveAnchor) == Some(&Value::Bool(true)) || s.has(Keyword::Id) {
                self.0.push(ptr.clone());
            }
        }
    }
    struct Rewrite<'a> {
        anchors: Vec<Pointer>,
        diags: &'a mut Diagnostics,
    }
    impl Visit for Rewrite<'_> {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            s.remove(Keyword::RecursiveAnchor.as_str());
            let Some(Value::String(r)) = s.remove(Keyword::RecursiveRef.as_str()) else { return };
            if r != "#" {
                // Any other value resolves statically like `$ref`.
                s.entry(Keyword::Ref.as_str()).or_insert(Value::String(r));
                return;
            }
            match nearest(&self.anchors, ptr) {
                Some(a) => {
                    s.entry(Keyword::Ref.as_str()).or_insert_with(|| Value::String(format!("#{}", fragment(a))));
                }
                None => self.diags.error(
                    join(ptr, Keyword::RecursiveRef.as_str()),
                    "`$recursiveRef: \"#\"` has no enclosing schema with `$recursiveAnchor: true` or `$id`",
                ),
            }
        }
    }

    if !crate::json::mentions(&doc, Keyword::RecursiveRef.as_str()) {
        return doc;
    }
    extend_recursive(&mut doc, diags);
    let mut anchors = Anchors(vec![]);
    walk::walk(&mut doc, &mut anchors);
    walk::walk(&mut doc, &mut Rewrite { anchors: anchors.0, diags });
    doc
}

/// Returns the longest pointer in `anchors` that is `ptr` or encloses it.
fn nearest<'a>(anchors: &'a [Pointer], ptr: &Pointer) -> Option<&'a Pointer> {
    anchors.iter().filter(|a| ptr.starts_with(a)).max_by_key(|a| a.as_str().len())
}

/// Rounds of unfolding in [`extend_recursive`]. A chain unfolds one level a round. Real chains are short.
const MAX_PASSES: usize = 8;

/// Does the schema at `ptr` (following `$ref`s) contain a `$recursiveRef`
/// whose own resource is anchored? Then it resolves dynamically.
fn reaches(index: &Doc, ptr: &Pointer, anchored: &[Pointer], seen: &mut BTreeSet<Pointer>) -> bool {
    fn go(index: &Doc, v: &Value, at: &Pointer, anchored: &[Pointer], seen: &mut BTreeSet<Pointer>) -> bool {
        match v {
            Value::Object(o) => {
                if o.has(Keyword::RecursiveRef) && nearest(anchored, at).is_some() {
                    return true;
                }
                if let Some(t) = o.keyword(Keyword::Ref).and_then(Value::as_str).and_then(|r| index.local_pointer(r))
                    && seen.insert(t.clone())
                    && pointer(&index.root, &t).is_some_and(|tv| go(index, tv, &t, anchored, seen))
                {
                    return true;
                }
                o.iter().any(|(k, c)| !crate::json::is_data("", k) && go(index, c, &join(at, k), anchored, seen))
            }
            Value::Array(a) => {
                a.iter().enumerate().any(|(i, c)| go(index, c, &join(at, &i.to_string()), anchored, seen))
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
        }
    }
    pointer(&index.root, ptr).is_some_and(|v| go(index, v, ptr, anchored, seen))
}

/// Makes dynamic scope lexical. A `$ref` inside a schema E with
/// `$recursiveAnchor: true` that reaches a `$recursiveRef` of another
/// anchored schema R evaluates R in the dynamic scope of E. The recursion of R lands on
/// E (the outer one). Replace that `$ref` with a copy of its target as an
/// `allOf` member. That is what `$ref` next to siblings means. Remove the own
/// anchor of the copy. E is then the nearest anchor of every
/// `$recursiveRef` in it. Chains (F extends E extends R) unfold one level a
/// round.
fn extend_recursive(doc: &mut Value, diags: &mut Diagnostics) {
    use crate::walk::{self, Obj, Visit};

    #[derive(Default)]
    struct Sites {
        /// Schemas with `$recursiveAnchor: true`.
        anchored: Vec<Pointer>,
        /// (pointer, `$ref`) of every schema with a `$ref`.
        refs: Vec<(Pointer, String)>,
    }
    impl Visit for Sites {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            if s.keyword(Keyword::RecursiveAnchor) == Some(&Value::Bool(true)) {
                self.anchored.push(ptr.clone());
            }
            if let Some(r) = s.keyword(Keyword::Ref).and_then(Value::as_str) {
                self.refs.push((ptr.clone(), r.to_owned()));
            }
        }
    }

    for _ in 0..MAX_PASSES {
        let mut sites = Sites::default();
        walk::walk(doc, &mut sites);
        let index = Doc::new(doc.clone());
        let mut changed = false;
        for (ptr, r) in &sites.refs {
            let Some(outer) = nearest(&sites.anchored, ptr) else { continue };
            let Some(target) = index.local_pointer(r) else { continue };
            let within = |a: &Pointer, b: &Pointer| a.starts_with(b);
            // Inside its own resource or an enclosing one. Static and dynamic agree.
            if within(&target, outer) || within(outer, &target) {
                continue;
            }
            if !reaches(&index, &target, &sites.anchored, &mut BTreeSet::from([target.clone()])) {
                continue;
            }
            let Some(mut copy) = pointer(&index.root, &target).cloned() else { continue };
            if let Value::Object(c) = &mut copy {
                c.remove(Keyword::RecursiveAnchor.as_str());
                c.remove(Keyword::Id.as_str());
            }
            if let Some(Value::Object(site)) = doc.pointer_mut(ptr.as_str()) {
                site.remove(Keyword::Ref.as_str());
                match site.get_mut(Keyword::AllOf.as_str()) {
                    Some(Value::Array(all)) => all.push(copy),
                    _ => {
                        site.insert(Keyword::AllOf.as_str().into(), Value::Array(vec![copy]));
                    }
                }
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
    diags.warning(
        Pointer::root(),
        "`$recursiveRef` extensions nest more than 8 deep: deeper ones resolve to the extended schema. Nest them at \
         most 8 deep",
    );
}

/// Returns a JSON pointer as a URI fragment: characters outside RFC 3986 `pchar`
/// percent-encoded.
fn fragment(ptr: &Pointer) -> String {
    let mut out = String::with_capacity(ptr.as_str().len());
    for b in ptr.as_str().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A YAML 1.1 `no` is `false`. A `$ref` into `/paths` inside a copied path target is copied too.
    #[test]
    fn a_yaml_no_is_false_and_a_chain_of_path_refs_is_copied() {
        let to = |path: &str| json!({"$ref": format!("#/paths/~1{path}/get/responses/200")});
        let doc = json!({
            "openapi": "3.0.3", "info": {"title": "t", "version": "1"},
            "paths": {
                "/orders": {"get": {"deprecated": "no", "responses": {"200": to("items")}}},
                "/items": {"get": {"responses": {"200": to("stock")}}},
                "/stock": {"get": {"responses": {"200": {"description": "in stock"}}}}
            }
        });
        let mut d = Diagnostics::default();
        let (up, _) = to_v32(doc, &mut d).unwrap();
        let orders = &up["paths"]["/orders"]["get"];
        assert_eq!(orders["deprecated"], false);
        assert_eq!(orders["responses"]["200"]["description"], "in stock");
    }

    /// A `$ref` to a schema inside its own `$recursiveAnchor` resource stays: the recursion lands on that resource.
    #[test]
    fn a_reference_inside_its_own_recursive_resource_stays() {
        let doc = json!({
            "openapi": "3.1.0", "info": {"title": "t", "version": "1"},
            "components": {"schemas": {"Category": {
                "$recursiveAnchor": true, "type": "object",
                "properties": {
                    "node": {"type": "object", "properties": {"parent": {"$recursiveRef": "#"}}},
                    "child": {"$ref": "#/components/schemas/Category/properties/node"}
                }
            }}}
        });
        let mut d = Diagnostics::default();
        let (up, _) = to_v32(doc, &mut d).unwrap();
        let child = &up["components"]["schemas"]["Category"]["properties"]["child"];
        assert!(child.get("allOf").is_none(), "{child:#}");
    }

    /// A schema inside a callback is upgraded as any other: 3.0 `nullable` becomes a `null` type.
    #[test]
    fn a_callback_schema_is_upgraded() {
        let doc = json!({
            "openapi": "3.0.3",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {"responses": {"204": {"description": "ok"}}, "callbacks": {"done": {
                "{$request.body#/url}": {"post": {
                    "requestBody": {"content": {"application/json": {"schema": {"type": "string", "nullable": true}}}},
                    "responses": {"204": {"description": "ok"}}
                }},
                "x-note": {"post": {"requestBody": {"content": {"application/json": {"schema": {"nullable": true}}}}}}
            }}}}}
        });
        let mut d = Diagnostics::default();
        let (up, _) = to_v32(doc, &mut d).unwrap();
        let op = &up["paths"]["/a"]["post"]["callbacks"]["done"]["{$request.body#/url}"]["post"];
        assert_eq!(op["requestBody"]["content"]["application/json"]["schema"], json!({"type": ["string", "null"]}));
        let note = &up["paths"]["/a"]["post"]["callbacks"]["done"]["x-note"];
        let kept = json!({"post": {"requestBody": {"content": {"application/json": {"schema": {"nullable": true}}}}}});
        assert_eq!(note, &kept, "an extension is left alone");
    }

    /// A 3.0 response header leaves the two Parameter Object fields that 3.1 has no more.
    #[test]
    fn a_header_drops_the_fields_of_a_parameter() {
        let doc = json!({
            "openapi": "3.0.3",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {"responses": {"200": {"description": "ok", "headers": {
                "X-A": {"schema": {"type": "string"}, "allowEmptyValue": true, "allowReserved": true}
            }}}}}}
        });
        let mut d = Diagnostics::default();
        let (up, _) = to_v32(doc, &mut d).unwrap();
        let h = &up["paths"]["/a"]["get"]["responses"]["200"]["headers"]["X-A"];
        assert_eq!(h, &json!({"schema": {"type": "string"}}));
    }

    #[test]
    fn yaml_1_1_booleans_in_boolean_fields() {
        let doc = json!({
            "swagger": "2.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {
                "parameters": [{"in": "query", "name": "y", "type": "string", "required": "yes"}],
                "responses": {"200": {"description": "ok", "examples": {"application/json": {"required": "yes"}}}}
            }}}
        });
        let mut d = Diagnostics::default();
        let (up, _) = to_v32(doc, &mut d).unwrap();
        let p = &up["paths"]["/a"]["get"]["parameters"][0];
        assert_eq!((p["name"].clone(), p["required"].clone()), (json!("y"), json!(true)));
        // Example data is left alone.
        assert_eq!(
            up["paths"]["/a"]["get"]["responses"]["200"]["content"]["application/json"]["example"]["required"],
            "yes"
        );
    }

    #[test]
    fn swagger_reaches_32_and_parses() {
        let doc = json!({
            "swagger": "2.0",
            "info": {"title": "t", "version": "1"},
            "host": "x.com",
            "paths": {"/a": {"get": {
                "parameters": [{"in": "query", "name": "n", "type": "integer", "x-nullable": true}],
                "responses": {"200": {"description": "ok", "schema": {"type": "string"}}}
            }}}
        });
        let mut d = Diagnostics::default();
        let (up, _) = to_v32(doc, &mut d).unwrap();
        assert_eq!(up["openapi"], "3.2.0");
        assert_eq!(up["paths"]["/a"]["get"]["parameters"][0]["schema"]["type"], json!(["integer", "null"]));
        crate::spec::from_value(up).unwrap();
    }
}
