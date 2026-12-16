//! References followed to the object they point at.

use serde_json::Value;

use super::types::Builder;
use crate::json::Pointer;

/// Returns the object that `v` (at `ptr`) refers to and where it is.
pub(crate) fn resolve_value(b: &Builder<'_>, v: &Value, ptr: &Pointer) -> Option<(Value, Pointer)> {
    // 3.1+ Reference Object: its `summary` and `description` "SHOULD override that of the referenced
    // component". The one nearest the use wins along a chain of references.
    let mut overrides = serde_json::Map::new();
    let (mut v, p) = b.doc.follow_refs(v.clone(), ptr.clone(), |reference, _| {
        for field in ["summary", "description"] {
            if let Some(text) = reference.get(field).filter(|t| t.is_string()) {
                overrides.entry(field).or_insert_with(|| text.clone());
            }
        }
    })?;
    if let Value::Object(o) = &mut v {
        o.extend(overrides);
    }
    Some((v, p))
}
