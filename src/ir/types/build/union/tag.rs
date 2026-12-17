//! The tag of a union inferred from its branches: one property with distinct constants in every branch.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::ir::types::rewrite::FALLBACK;
use crate::ir::types::{UnionMode, Variant};
use crate::json;
use crate::json::{Fields, Keyword, Pointer};

/// Returns a union tagged by one property with distinct constants in every branch
/// (a conditional union's fallback branch accepts every other value).
pub(crate) fn inferred_tag(
    branches: &[(Value, Pointer)],
    resolved: &[Option<serde_json::Map<String, Value>>],
    out: &mut [Variant],
) -> Option<UnionMode> {
    let candidates: Vec<String> = resolved
        .first()?
        .as_ref()?
        .keyword(Keyword::Properties)
        .and_then(Value::as_object)
        .map(|p| p.keys().cloned().collect())?;
    let fallback = branches.iter().position(|(b, _)| b.get(FALLBACK) == Some(&Value::Bool(true)));
    for prop in candidates {
        let tags: Option<Vec<Vec<String>>> = resolved
            .iter()
            .enumerate()
            .map(|(i, r)| if Some(i) == fallback { Some(vec![]) } else { r.as_ref().and_then(|m| consts_of(m, &prop)) })
            .collect();
        let Some(tags) = tags else { continue };
        // A branch that does not require the property also accepts a value without it: no tag then picks it.
        let required = resolved
            .iter()
            .enumerate()
            .all(|(i, r)| Some(i) == fallback || r.as_ref().is_some_and(|m| requires(m, &prop)));
        if !required {
            continue;
        }
        let all: Vec<&String> = tags.iter().flatten().collect();
        if distinct(&all) && !all.is_empty() {
            for (v, tag) in out.iter_mut().zip(tags) {
                v.tags = tag;
            }
            return Some(UnionMode::Tagged { property: prop, default: fallback });
        }
    }
    None
}

/// Returns the property that two or more branches pin to distinct constants, and the constant of each branch. Unlike a
/// tag, a branch may leave it out or not require it: the constant picks only whose error a value that no branch accepts
/// reports.
pub(crate) fn pins(resolved: &[Option<serde_json::Map<String, Value>>]) -> Option<(String, Vec<Option<String>>)> {
    let names: BTreeSet<&String> = resolved
        .iter()
        .flatten()
        .filter_map(|m| m.keyword(Keyword::Properties).and_then(Value::as_object))
        .flat_map(serde_json::Map::keys)
        .collect();
    names.into_iter().find_map(|prop| {
        let pinned: Vec<Option<String>> = resolved.iter().map(|r| r.as_ref().and_then(|m| const_of(m, prop))).collect();
        let all: Vec<&String> = pinned.iter().flatten().collect();
        (all.len() > 1 && distinct(&all)).then(|| (prop.clone(), pinned))
    })
}

/// Returns whether no two of `values` are equal.
pub(crate) fn distinct(values: &[&String]) -> bool {
    values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

/// Does a branch require `prop`, in its own `required` or in that of one of its `allOf` members?
fn requires(m: &serde_json::Map<String, Value>, prop: &str) -> bool {
    let own = |m: &serde_json::Map<String, Value>| {
        m.keyword(Keyword::Required).and_then(Value::as_array).is_some_and(|r| r.iter().any(|x| x == prop))
    };
    own(m)
        || m.keyword(Keyword::AllOf)
            .and_then(Value::as_array)
            .is_some_and(|all| all.iter().filter_map(Value::as_object).any(own))
}

/// Returns the string values that a branch pins `prop` to. That is its `const` or every value of its `enum`.
pub(crate) fn consts_of(m: &serde_json::Map<String, Value>, prop: &str) -> Option<Vec<String>> {
    if let Some(c) = const_of(m, prop) {
        return Some(vec![c]);
    }
    let values = m.keyword(Keyword::Properties)?.get(prop)?.keyword(Keyword::Enum)?.as_array()?;
    let strings: Option<Vec<String>> = values.iter().map(json::owned_str).collect();
    strings.filter(|s| !s.is_empty())
}

pub(crate) fn const_of(m: &serde_json::Map<String, Value>, prop: &str) -> Option<String> {
    let p = m.keyword(Keyword::Properties)?.get(prop)?;
    if let Some(c) = p.keyword(Keyword::Const).and_then(Value::as_str) {
        return Some(c.to_owned());
    }
    match p.keyword(Keyword::Enum).and_then(Value::as_array) {
        Some(values) if values.len() == 1 => values[0].as_str().map(String::from),
        _ => None,
    }
}
