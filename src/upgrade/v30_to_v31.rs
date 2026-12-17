//! Schemas move from the 3.0 dialect to JSON Schema 2020-12.
//!
//! | OpenAPI 3.0 | OpenAPI 3.1 |
//! | --- | --- |
//! | `nullable: true` | `"null"` in `type`, in `enum` or in an `anyOf` branch |
//! | Boolean `exclusiveMinimum` and `exclusiveMaximum` | Their numeric form |
//! | `example` in a schema | `examples: [example]` |
//! | `x-jsonschema-*` extensions | The JSON Schema keywords they carry |
//! | `x-oai-license-identifier` | The license `identifier` |
//!
//! What is lost:
//!
//! - `allowEmptyValue` and `allowReserved` on a header. 3.0 allowed them there without effect. 3.1 has neither.
//! - `allowReserved` on a parameter that is not in the query: 3.0 allowed it there without effect. Left out with a
//!   warning, as 3.2 would apply it.
//! - A registered extension whose field is also set. The field wins.

use serde_json::{Value, json};

use super::{Move, Moves};
use crate::diag::Diagnostics;
use crate::json::{Category, Fields, Keyword, Member, Pointer, join};
use crate::walk::{self, Obj, Visit};

/// Returns `doc` as a 3.1 document, with the values that moved.
pub(super) fn upgrade(mut doc: Value, diags: &mut Diagnostics) -> (Value, Vec<Move>) {
    let mut schemas = Schemas { diags, moves: Moves::default() };
    walk::walk(&mut doc, &mut schemas);
    let Schemas { diags, mut moves } = schemas;
    if let Some(root) = doc.as_object_mut() {
        if let Some(Value::Object(license)) =
            root.get_mut(Member::Info.as_str()).and_then(|i| i.get_mut(Member::License.as_str()))
        {
            super::extensions::promote(
                license,
                &[("x-oai-license-identifier", Member::Identifier)],
                &Pointer::from_escaped("/info/license"),
                diags,
                &mut moves,
            );
        }
        root.insert(Member::OpenApi.as_str().into(), json!("3.1.1"));
    }
    (doc, moves.0)
}

/// JSON Schema keywords a 3.0 schema can only carry as registered `x-jsonschema-*` extensions; 3.1 has them all.
const JSONSCHEMA: &[(&str, Keyword)] = &[
    ("x-jsonschema-$anchor", Keyword::Anchor),
    ("x-jsonschema-contains", Keyword::Contains),
    ("x-jsonschema-minContains", Keyword::MinContains),
    ("x-jsonschema-maxContains", Keyword::MaxContains),
    ("x-jsonschema-contentEncoding", Keyword::ContentEncoding),
    ("x-jsonschema-contentMediaType", Keyword::ContentMediaType),
    ("x-jsonschema-contentSchema", Keyword::ContentSchema),
    ("x-jsonschema-dependentSchemas", Keyword::DependentSchemas),
    ("x-jsonschema-if", Keyword::If),
    ("x-jsonschema-then", Keyword::Then),
    ("x-jsonschema-else", Keyword::Else),
    ("x-jsonschema-examples", Keyword::Examples),
    ("x-jsonschema-patternProperties", Keyword::PatternProperties),
    ("x-jsonschema-propertyNames", Keyword::PropertyNames),
    ("x-jsonschema-unevaluatedProperties", Keyword::UnevaluatedProperties),
];

struct Schemas<'a> {
    diags: &'a mut Diagnostics,
    moves: Moves,
}

impl Visit for Schemas<'_> {
    fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
        // Before the children are walked. So the promoted subschemas (`if`, `contains`, ...) are upgraded too.
        super::extensions::promote(s, JSONSCHEMA, ptr, self.diags, &mut self.moves);
        nullable(s, ptr, &mut self.moves);
        for dropped in ref_siblings(s) {
            self.diags.warning(
                join(ptr, &dropped),
                format!(
                    "`{dropped}` next to `$ref` has no effect in OpenAPI 3.0 and is left out. Put it in the \
                     referenced schema or in an `allOf`"
                ),
            );
        }
        exclusive(s, Keyword::ExclusiveMinimum, Keyword::Minimum);
        exclusive(s, Keyword::ExclusiveMaximum, Keyword::Maximum);
    }

    fn header(&mut self, h: &mut Obj, _ptr: &Pointer) {
        // A 3.0 Header Object accepts these two Parameter Object fields with no effect on a header. 3.1 has neither.
        h.remove(Member::AllowEmptyValue.as_str());
        h.remove(Member::AllowReserved.as_str());
    }

    fn parameter(&mut self, p: &mut Obj, ptr: &Pointer) {
        // 3.0 applies `allowReserved` to query parameters only and lets it sit elsewhere with no effect. 3.2 would apply
        // it, so it goes.
        if p.keyword(Member::In).and_then(Value::as_str) != Some("query")
            && p.remove(Member::AllowReserved.as_str()).is_some()
        {
            self.diags.warning(
                join(ptr, Member::AllowReserved.as_str()),
                "in OpenAPI 3.0 `allowReserved` applies to query parameters only: here it does nothing, so it is left \
                 out. Remove it",
            );
        }
    }
}

/// Rewrites the 3.0 `nullable` of the schema `s` at `ptr`, and records in `moves` the `$ref` or `allOf` that moves
/// into a branch of `anyOf`.
fn nullable(s: &mut Obj, ptr: &Pointer, moves: &mut Moves) {
    let Some(flag) = s.remove(Keyword::Nullable.as_str()) else { return };
    if flag != Value::Bool(true) {
        return;
    }
    let null = json!("null");
    match s.get_mut(Keyword::Type.as_str()) {
        Some(Value::String(t)) => {
            let t = std::mem::take(t);
            s.insert(Keyword::Type.as_str().into(), json!([t, "null"]));
        }
        Some(Value::Array(ts)) => {
            if !ts.contains(&null) {
                ts.push(null);
            }
        }
        _ => {
            // No `type`: nullability must be added as a union branch.
            if let Some(Value::Array(branches)) = s.get_mut(Keyword::OneOf.as_str()) {
                branches.push(json!({Keyword::Type.as_str(): "null"}));
            } else if let Some(Value::Array(branches)) = s.get_mut(Keyword::AnyOf.as_str()) {
                branches.push(json!({Keyword::Type.as_str(): "null"}));
            } else if s.has(Keyword::Ref) || s.has(Keyword::AllOf) {
                // `{$ref: X, nullable: true}` and `{allOf: [X], nullable: true}`
                // are the common 3.0 idioms for "nullable X".
                let mut inner = Obj::new();
                let branch = join(&join(ptr, Keyword::AnyOf.as_str()), "0");
                for key in [Keyword::Ref, Keyword::AllOf] {
                    if let Some(v) = s.remove(key.as_str()) {
                        inner.insert(key.as_str().into(), v);
                        moves.push(&join(ptr, key.as_str()), join(&branch, key.as_str()));
                    }
                }
                s.insert(
                    Keyword::AnyOf.as_str().into(),
                    json!([Value::Object(inner), {Keyword::Type.as_str(): "null"}]),
                );
            }
            // Otherwise the schema has no type constraint and already accepts null.
        }
    }
    if let Some(Value::Array(values)) = s.get_mut(Keyword::Enum.as_str())
        && !values.contains(&Value::Null)
    {
        values.push(Value::Null);
    }
}

/// Drops the keywords next to `$ref`, which up to 3.0 (JSON Schema draft-04/05) are ignored.
/// In 2020-12 they would apply, so dropping them keeps them meaning nothing. Annotations
/// stay because they never change a type. Runs after `nullable`. 3.0 tooling
/// honours that next to `$ref` and it is converted first.
///
/// Returns the keywords that it dropped: a limit that its author may have meant.
fn ref_siblings(s: &mut Obj) -> Vec<String> {
    let keep = |k: &str| {
        Keyword::of(k).is_some_and(|k| k == Keyword::Ref || k.is(Category::Annotation)) || k.starts_with("x-")
    };
    if !s.has(Keyword::Ref) {
        return vec![];
    }
    let dropped: Vec<String> = s.keys().filter(|k| !keep(k)).cloned().collect();
    s.retain(|k, _| keep(k));
    dropped
}

pub(super) fn exclusive(s: &mut Obj, flag: Keyword, bound: Keyword) {
    let (flag_key, bound_key) = (flag.as_str(), bound.as_str());
    match s.keyword(flag) {
        Some(Value::Bool(true)) => {
            s.remove(flag_key);
            if let Some(bound) = s.remove(bound_key) {
                s.insert(flag_key.into(), bound);
            }
        }
        Some(Value::Bool(false)) => {
            s.remove(flag_key);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(schema: &Value) -> Value {
        let mut doc = json!({"openapi": "3.0.3", "components": {"schemas": {"S": schema}}});
        doc = upgrade(doc, &mut Diagnostics::default()).0;
        doc["components"]["schemas"]["S"].clone()
    }

    /// A list of types gets `null` once.
    #[test]
    fn a_nullable_list_of_types_gets_null_once() {
        assert_eq!(up(&json!({"type": ["string"], "nullable": true}))["type"], json!(["string", "null"]));
        assert_eq!(up(&json!({"type": ["string", "null"], "nullable": true}))["type"], json!(["string", "null"]));
    }

    /// `allowReserved` on a path parameter is valid in 3.0 and does nothing: it goes with a warning, not an error. On a
    /// query parameter it stays.
    #[test]
    fn an_inactive_allow_reserved_is_left_out_with_a_warning() {
        let mut d = Diagnostics::default();
        let (doc, _) = upgrade(
            json!({"openapi": "3.0.3", "paths": {"/a/{p}": {"parameters": [
                {"name": "p", "in": "path", "required": true, "allowReserved": true, "schema": {"type": "string"}},
                {"name": "q", "in": "query", "allowReserved": true, "schema": {"type": "string"}}
            ]}}}),
            &mut d,
        );
        let ps = &doc["paths"]["/a/{p}"]["parameters"];
        assert!(ps[0].get("allowReserved").is_none());
        assert_eq!(ps[1]["allowReserved"], true);
        assert!(!d.has_errors() && d.iter().count() == 1, "{d:?}");
    }

    /// `x-jsonschema-*` keywords become JSON Schema keywords. Their subschemas are upgraded as well.
    #[test]
    fn registered_jsonschema_extensions_become_keywords() {
        let s = up(&json!({
            "type": "object",
            "x-jsonschema-if": {"properties": {"kind": {"enum": ["a"]}}},
            "x-jsonschema-then": {"required": ["a"], "properties": {"a": {"type": "string", "nullable": true}}},
            "x-jsonschema-propertyNames": {"pattern": "^[a-z]+$"},
            "x-jsonschema-examples": [{"kind": "a"}],
            "example": {"ignored": true}
        }));
        assert_eq!(s["if"], json!({"properties": {"kind": {"enum": ["a"]}}}));
        assert_eq!(s["then"]["properties"]["a"]["type"], json!(["string", "null"]), "promoted subschemas are upgraded");
        assert_eq!(s["propertyNames"]["pattern"], "^[a-z]+$");
        assert_eq!(s["examples"], json!([{"kind": "a"}]), "the registered `examples` wins over `example`");
        assert!(s.as_object().is_some_and(|o| o.keys().all(|k| !k.starts_with("x-jsonschema-"))), "{s}");
        let mut doc = json!({"openapi": "3.0.3", "info": {"title": "t", "version": "1",
            "license": {"name": "MIT", "x-oai-license-identifier": "MIT"}}, "paths": {}});
        doc = upgrade(doc, &mut Diagnostics::default()).0;
        assert_eq!(doc["info"]["license"], json!({"name": "MIT", "identifier": "MIT"}));
    }

    #[test]
    fn nullable_type() {
        assert_eq!(up(&json!({"type": "string", "nullable": true})), json!({"type": ["string", "null"]}));
        assert_eq!(up(&json!({"type": "string", "nullable": false})), json!({"type": "string"}));
    }

    #[test]
    fn nullable_enum_gets_null_value() {
        assert_eq!(
            up(&json!({"type": "string", "enum": ["a"], "nullable": true})),
            json!({"type": ["string", "null"], "enum": ["a", null]})
        );
    }

    #[test]
    fn nullable_ref_becomes_any_of() {
        assert_eq!(
            up(&json!({"allOf": [{"$ref": "#/components/schemas/A"}], "nullable": true, "description": "d"})),
            json!({"description": "d", "anyOf": [{"allOf": [{"$ref": "#/components/schemas/A"}]}, {"type": "null"}]})
        );
    }

    /// A keyword next to a 3.0 `$ref` is left out with a warning that names it: its author may have meant a limit.
    #[test]
    fn a_dropped_ref_sibling_is_a_warning() {
        let mut diags = Diagnostics::default();
        let doc =
            json!({"components": {"schemas": {"B": {"$ref": "#/components/schemas/A", "maxLength": 3, "x-k": 1}}}});
        upgrade(doc, &mut diags);
        let at: Vec<&str> = diags.iter().map(|d| d.pointer.as_str()).collect();
        assert_eq!(at, ["/components/schemas/B/maxLength"]);
    }

    #[test]
    fn ref_siblings_are_ignored_as_in_v30() {
        assert_eq!(
            up(&json!({"$ref": "#/components/schemas/A", "type": "string", "maxLength": 3, "description": "d"})),
            json!({"$ref": "#/components/schemas/A", "description": "d"})
        );
    }

    /// Every annotation stays beside a 3.0 `$ref`: it changes no type.
    #[test]
    fn annotations_beside_a_ref_stay() {
        let annotated =
            json!({"$ref": "#/components/schemas/A", "example": 1, "$comment": "c", "externalDocs": {"url": "u"}});
        assert_eq!(up(&annotated), annotated);
    }

    #[test]
    fn exclusive_bounds_become_numbers() {
        assert_eq!(
            up(
                &json!({"type": "integer", "minimum": 1, "exclusiveMinimum": true, "maximum": 9, "exclusiveMaximum": false})
            ),
            json!({"type": "integer", "exclusiveMinimum": 1, "maximum": 9})
        );
    }

    #[test]
    fn nested_schemas_are_upgraded() {
        let out = up(&json!({"type": "object", "properties": {"a": {"type": "integer", "nullable": true}}}));
        assert_eq!(out["properties"]["a"], json!({"type": ["integer", "null"]}));
    }
}
