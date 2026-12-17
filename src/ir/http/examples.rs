//! The documented examples of a parameter, a header or a media type.

use serde_json::Value;

use crate::ir::refs::resolve_value;
use crate::ir::types::Builder;
use crate::json::{Fields, Member, Pointer, join};

/// Returns the documented examples of a parameter or media type as (JSON pointer, value).
///
/// Reads `example` and `examples` (Example Objects with `$ref`s followed). 3.2
/// `dataValue` wins over `value`. For a JSON media type (`json: true`)
/// `serializedValue` and an `externalValue` file (relative to the
/// description) are parsed as JSON.
pub(super) fn examples_of(b: &mut Builder<'_>, obj: &Value, ptr: &Pointer, json: bool) -> Vec<(Pointer, Value)> {
    let mut out = vec![];
    if let Some(v) = obj.keyword(Member::Example) {
        out.push((join(ptr, Member::Example.as_str()), v.clone()));
    }
    if let Some(Value::Object(m)) = obj.keyword(Member::Examples) {
        for (k, e) in m {
            let at = join(&join(ptr, Member::Examples.as_str()), k);
            let Some((e, _)) = resolve_value(b, e, &at) else { continue };
            if let Some(v) = e.keyword(Member::DataValue).or_else(|| e.keyword(Member::Value)) {
                out.push((at, v.clone()));
            } else if let Some(text) = e.keyword(Member::SerializedValue).and_then(Value::as_str).filter(|_| json) {
                match serde_json::from_str(text) {
                    Ok(v) => out.push((join(&at, Member::SerializedValue.as_str()), v)),
                    Err(err) => b.diags.warning(
                        join(&at, Member::SerializedValue.as_str()),
                        format!("`serializedValue` is not JSON: {err}. Fix the value"),
                    ),
                }
            } else if let Some(uri) = e.keyword(Member::ExternalValue).and_then(Value::as_str).filter(|_| json) {
                let at = join(&at, Member::ExternalValue.as_str());
                let read = b.doc.externals.get(uri).cloned().unwrap_or_else(|| Err(format!("`{uri}` was not loaded")));
                let parsed =
                    read.and_then(|t| serde_json::from_str(&t).map_err(|err| format!("`{uri}` is not JSON: {err}")));
                match parsed {
                    Ok(v) => out.push((at, v)),
                    Err(err) => b.diags.warning(&at, format!("example not checked: {err}. Fix `externalValue`")),
                }
            }
        }
    }
    out
}

/// Examples of a parameter or header that give both `dataValue` and
/// `serializedValue` as (JSON pointer, value, encoded form).
pub(super) fn serialized_of(b: &Builder<'_>, obj: &Value, ptr: &Pointer) -> Vec<(Pointer, Value, String)> {
    let Some(Value::Object(m)) = obj.keyword(Member::Examples) else { return vec![] };
    m.iter()
        .filter_map(|(k, e)| {
            let at = join(&join(ptr, Member::Examples.as_str()), k);
            let (e, _) = resolve_value(b, e, &at)?;
            let data = e.keyword(Member::DataValue)?.clone();
            if let Some(wire) = e.keyword(Member::SerializedValue).and_then(Value::as_str) {
                return Some((join(&at, Member::SerializedValue.as_str()), data, wire.to_owned()));
            }
            // The encoded form in a file of its own (`./examples/orders.xml`). It was loaded with the document.
            let uri = e.keyword(Member::ExternalValue)?.as_str()?;
            let text = b.doc.externals.get(uri)?.as_ref().ok()?.clone();
            Some((join(&at, Member::ExternalValue.as_str()), data, text))
        })
        .collect()
}
