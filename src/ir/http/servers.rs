//! The servers of an operation and the names that the caller picks them by.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::ir::Server;
use crate::ir::names::{Name, unique_sorted};
use crate::ir::types::Builder;
use crate::json;
use crate::json::{Fields, Keyword, Member, Pointer, join};

/// Names each of several servers, for the caller to pick one by name: a position would follow the document order. A
/// server without a `name` or `description`, or with one that another server shares, is named after the words of its
/// URL without the scheme. Names still equal are numbered in the sorted order of their URLs, and each numbered one
/// warns.
pub(super) fn name_servers(b: &mut Builder<'_>, servers: &mut [Server], ptr: &Pointer) {
    let key = |s: &Server| s.name.as_deref().map(Name::new).map(|n| n.key());
    let keys: Vec<_> = servers.iter().map(key).collect();
    for s in servers.iter_mut() {
        if s.name.is_none() || keys.iter().filter(|k| **k == key(s)).count() > 1 {
            let rest = s.url.split_once("://").map_or(s.url.as_str(), |(_, rest)| rest);
            let words: Vec<_> = rest.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
            s.name = Some(words.join(" "));
        }
    }
    let group =
        servers.iter().map(|s| (Name::new(s.name.as_deref().unwrap_or_default()), (s.url.len(), s.url.clone())));
    let names = unique_sorted(group.collect(), &mut BTreeSet::new());
    for (i, (s, name)) in servers.iter_mut().zip(names).enumerate() {
        let base = Name::new(s.name.as_deref().unwrap_or_default());
        if name.key() != base.key() {
            b.diags.warning(
                join(ptr, &i.to_string()),
                format!(
                    "this server has the name of another one: it is `{}` and the other keeps `{}`. Give one a \
                     distinct `name`",
                    name.pascal(),
                    base.pascal()
                ),
            );
        }
        s.name = Some(name.snake());
    }
}

/// Returns one Server Object (url, name, variables).
pub(crate) fn server(s: &Value) -> Option<Server> {
    let url = s.keyword(Member::Url)?.as_str()?.to_owned();
    let variables = s
        .keyword(Member::Variables)
        .and_then(Value::as_object)
        .map(|vars| {
            vars.iter()
                .map(|(name, v)| {
                    let default = v.keyword(Member::Default).and_then(Value::as_str).unwrap_or("").to_owned();
                    let allowed = v
                        .keyword(Keyword::Enum)
                        .and_then(Value::as_array)
                        .map(|a| json::strings(a))
                        .unwrap_or_default();
                    (name.clone(), default, allowed)
                })
                .collect()
        })
        .unwrap_or_default();
    let text = |k: Member| json::string(s, k);
    let mut lines: Vec<String> = text(Member::Description).into_iter().collect();
    for (name, v) in s.keyword(Member::Variables).and_then(Value::as_object).into_iter().flatten() {
        if let Some(d) = v.keyword(Member::Description).and_then(Value::as_str).filter(|d| !d.trim().is_empty()) {
            lines.push(format!("`{name}`: {}", d.trim()));
        }
    }
    let doc = (!lines.is_empty()).then(|| lines.join("\n\n"));
    Some(Server { url, name: text(Member::Name).or_else(|| text(Member::Description)), variables, doc })
}
