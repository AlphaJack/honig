//! Overlays: Overlay Specification 1.0 to 1.2.
//!
//! An overlay is an ordered list of actions. Each selects nodes of the description with an RFC 9535 `JSONPath`
//! and updates them, copies another node into them or removes them. They apply to the root document as written
//! before bundling and upgrading.

use std::fmt;

use serde_json::{Map, Value};
use serde_json_path::JsonPath;

use crate::asyncapi::Overlaid;
use crate::diag::Diagnostics;
use crate::json::{Fields, Member, Pointer, join, referred_component};
use crate::upgrade::Move;

/// One step from a node to a child.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(usize),
}

/// What an action puts into its targets.
enum Change {
    Remove,
    /// The value, and where it is written: in the overlay for an `update`, in the description for a `copy`.
    Merge(Value, Pointer),
}

/// Why an action cannot apply.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ActionError {
    NotObject,
    NoTarget,
    InvalidRef,
    NoReusable(String),
    InvalidPath { path: String, reason: String },
    InvalidRegex { regex: String, reason: String },
    UpdateAndCopy,
    CopyNotPath,
    CopyCount(usize),
    MixedTargets,
    Incompatible(Mismatch),
    TargetInFields,
}

/// The `update` or `copy` value cannot merge into the target at `keys` (from the selected node down).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mismatch {
    keys: Vec<String>,
    value: Kind,
    target: Kind,
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotObject => write!(f, "an action is an object"),
            Self::NoTarget => write!(f, "an action needs a `target`"),
            Self::InvalidRef => write!(f, "`$ref` refers to a reusable action as `#/components/actions/<name>`"),
            Self::NoReusable(name) => write!(f, "no reusable action `{name}`"),
            Self::InvalidPath { path, reason } => write!(f, "`{path}` is not an RFC 9535 JSONPath: {reason}"),
            Self::InvalidRegex { regex, reason } => write!(f, "`{regex}` is not a valid regex: {reason}"),
            Self::UpdateAndCopy => write!(f, "an action has `update` or `copy`, not both"),
            Self::CopyNotPath => write!(f, "`copy` is a JSONPath"),
            Self::CopyCount(n) => write!(f, "`copy` selects {n} nodes, not one"),
            Self::MixedTargets => write!(f, "the target selects objects, arrays and primitives together"),
            Self::TargetInFields => {
                write!(f, "a reusable action's `fields` cannot have a `target`: the reference supplies it")
            }
            Self::Incompatible(Mismatch { keys, value, target }) => {
                let at = if keys.is_empty() { String::new() } else { format!(" at `{}`", keys.join(".")) };
                write!(f, "cannot merge {value} into {target}{at}")
            }
        }
    }
}

/// Applies the overlay `overlay` (named `name` in diagnostics) to `doc`, and returns what each action put into it.
/// A broken action is reported and skipped; the actions after it still apply.
pub(crate) fn apply(doc: &mut Value, overlay: &Value, name: &str, diags: &mut Diagnostics) -> Vec<Overlaid> {
    let mut own = Diagnostics::default();
    let actions = actions(doc, overlay, &mut own);
    diags.extend(own.in_file(name));
    actions.into_iter().map(|(moves, from_overlay)| Overlaid { file: name.into(), moves, from_overlay }).collect()
}

/// Applies the actions of `overlay` to `doc`, with diagnostics at pointers into the overlay. Returns the moves of each
/// action that applied, and whether its values come from the overlay.
fn actions(doc: &mut Value, overlay: &Value, diags: &mut Diagnostics) -> Vec<(Vec<Move>, bool)> {
    let mut applied = vec![];
    let Some(version) = overlay.keyword(Member::Overlay).and_then(Value::as_str) else {
        diags.error(Pointer::root(), "an overlay needs an `overlay` version");
        return applied;
    };
    if !["1.0.", "1.1.", "1.2."].iter().any(|v| version.starts_with(v)) {
        diags.error(
            Pointer::from_escaped("/overlay"),
            format!("unsupported Overlay version {version}: 1.0, 1.1 and 1.2 are"),
        );
        return applied;
    }
    // 1.0 appends an `update` to an array as one entry; from 1.1 an array is concatenated.
    let append_arrays = version.starts_with("1.0.");
    let Some(actions) = overlay.keyword(Member::Actions).and_then(Value::as_array) else {
        diags.error(Pointer::root(), "an overlay needs an `actions` list");
        return applied;
    };
    if actions.is_empty() {
        diags.error(Pointer::from_escaped("/actions"), "`actions` needs at least one action");
    }
    for field in [Member::Title.as_str(), Member::Version.as_str()] {
        if overlay.keyword(Member::Info).and_then(|i| i.get(field)).and_then(Value::as_str).is_none() {
            diags.error(join(&Pointer::from_escaped("/info"), field), format!("an overlay needs `info.{field}`"));
        }
    }
    if version.starts_with("1.2.") {
        identity(doc, overlay, diags);
    }
    for (i, action) in actions.iter().enumerate() {
        let at = join(&Pointer::from_escaped("/actions"), &i.to_string());
        match run(doc, overlay, action, &at, append_arrays, &mut applied) {
            Err(e) => diags.error(at, e.to_string()),
            // Not an error ("the action has no effect"). But a target that matches
            // nothing is most often a JSONPath that does not say what was meant.
            // RFC 9535 filters test the children of the node before them.
            Ok(0) => diags.push(crate::diag::Diagnostic {
                refuses: true,
                ..crate::diag::Diagnostic::warning(
                    join(&join(&Pointer::from_escaped("/actions"), &i.to_string()), Member::Target.as_str()),
                    "the target selects no nodes: the action does nothing. Fix `target` or remove the action",
                )
            }),
            Ok(_) => {}
        }
    }
    applied
}

/// Returns the Overlay 1.2 document identity. `extends` and `$self` name whole documents. So
/// they carry no fragment. An absolute `extends` refers to the `$self` of the description.
fn identity(doc: &Value, overlay: &Value, diags: &mut Diagnostics) {
    for (field, ptr) in [(Member::Extends.as_str(), "/extends"), (Member::SelfUri.as_str(), "/$self")] {
        if overlay.get(field).and_then(Value::as_str).is_some_and(|u| u.contains('#')) {
            diags.error(
                Pointer::from_escaped(ptr),
                format!("`{field}` identifies a whole document: it cannot have a `#` fragment"),
            );
        }
    }
    let absolute = |u: &str| crate::schema_ids::scheme(u).is_some();
    if let (Some(extends), Some(own)) =
        (overlay.keyword(Member::Extends).and_then(Value::as_str), doc.keyword(Member::SelfUri).and_then(Value::as_str))
        && absolute(extends)
        && extends != own
    {
        diags.push(crate::diag::Diagnostic {
            refuses: true,
            ..crate::diag::Diagnostic::warning(
                Pointer::from_escaped("/extends"),
                format!("`extends` is `{extends}` but the description's `$self` is `{own}`. Set `extends` to `{own}`"),
            )
        });
    }
}

/// Applies one action, at `at` in the overlay, and adds its moves to `applied`; returns how many nodes its target
/// selected.
fn run(
    doc: &mut Value,
    overlay: &Value,
    action: &Value,
    at: &Pointer,
    append_arrays: bool,
    applied: &mut Vec<(Vec<Move>, bool)>,
) -> Result<usize, ActionError> {
    let update_at = updated_at(action, at);
    let action = resolved(overlay, action)?;
    let target = action.keyword(Member::Target).and_then(Value::as_str).ok_or(ActionError::NoTarget)?;
    let targets = select(doc, target)?;
    let (change, from_overlay) = if action.keyword(Member::Remove) == Some(&Value::Bool(true)) {
        (Change::Remove, false)
    } else {
        match (action.keyword(Member::Update), action.keyword(Member::Copy)) {
            (Some(_), Some(_)) => return Err(ActionError::UpdateAndCopy),
            (Some(update), None) => (Change::Merge(update.clone(), update_at), true),
            (None, Some(copy)) => {
                let copy = copy.as_str().ok_or(ActionError::CopyNotPath)?;
                let source = select(doc, copy)?;
                let [path] = source.as_slice() else { return Err(ActionError::CopyCount(source.len())) };
                // Selected from this document a moment ago: the node is there.
                (Change::Merge(node(doc, path).cloned().unwrap_or_default(), pointer(path)), false)
            }
            (None, None) => return Ok(targets.len()),
        }
    };
    let mut moves = vec![];
    match change {
        Change::Remove => {
            moves = shifted(doc, &targets);
            // Last first: removing an array item leaves the indices before it valid.
            for path in targets.iter().rev() {
                remove(doc, path);
            }
        }
        Change::Merge(value, from) => {
            let kinds: Vec<Kind> = targets.iter().filter_map(|p| node(doc, p)).map(Kind::of).collect();
            if kinds.windows(2).any(|w| w[0] != w[1]) {
                return Err(ActionError::MixedTargets);
            }
            for path in &targets {
                if let Some(t) = node_mut(doc, path) {
                    merge_node(t, &value, append_arrays, (&from, &pointer(path)), &mut moves)?;
                }
            }
        }
    }
    applied.push((moves, from_overlay));
    Ok(targets.len())
}

/// Returns where the `update` of the action at `at` is written: in the action, or in the reusable action that it
/// refers to.
fn updated_at(action: &Value, at: &Pointer) -> Pointer {
    let reusable =
        action.keyword(Member::Ref).and_then(Value::as_str).and_then(|r| referred_component(r, Member::Actions));
    match reusable {
        Some(name) if !action.has(Member::Update) => {
            let reusable = Pointer::component(Member::Actions, &name);
            join(&join(&reusable, Member::Fields.as_str()), Member::Update.as_str())
        }
        _ => join(at, Member::Update.as_str()),
    }
}

/// Returns where each array item after one of `removed` was and where it is once they are removed.
fn shifted(doc: &Value, removed: &[Vec<Step>]) -> Vec<Move> {
    let mut moves = vec![];
    for (i, path) in removed.iter().enumerate() {
        let Some((Step::Index(_), parent)) = path.split_last() else { continue };
        if removed[..i].iter().any(|p| p.split_last().is_some_and(|(_, q)| q == parent)) {
            continue;
        }
        let gone: Vec<usize> = removed
            .iter()
            .filter_map(|p| match p.split_last() {
                Some((Step::Index(j), q)) if q == parent => Some(*j),
                _ => None,
            })
            .collect();
        let len = node(doc, parent).and_then(Value::as_array).map_or(0, Vec::len);
        let parent = pointer(parent);
        for (to, from) in (0..len).filter(|k| !gone.contains(k)).enumerate() {
            if to != from {
                moves.push((join(&parent, &from.to_string()), join(&parent, &to.to_string())));
            }
        }
    }
    moves
}

/// Returns the pointer of the node at `path`.
fn pointer(path: &[Step]) -> Pointer {
    path.iter().fold(Pointer::root(), |at, step| match step {
        Step::Key(k) => join(&at, k),
        Step::Index(i) => join(&at, &i.to_string()),
    })
}

/// Returns the action itself or a Reusable Action Reference (1.2) completed from `components.actions`. The own fields
/// of the reference (its `target`, `description` or any other) win over those of the reusable action.
fn resolved(overlay: &Value, action: &Value) -> Result<Map<String, Value>, ActionError> {
    let fields = action.as_object().ok_or(ActionError::NotObject)?;
    let Some(r) = fields.keyword(Member::Ref) else { return Ok(fields.clone()) };
    let name = r.as_str().and_then(|r| referred_component(r, Member::Actions)).ok_or(ActionError::InvalidRef)?;
    let reusable = overlay
        .pointer(Pointer::component(Member::Actions, &name).as_str())
        .ok_or_else(|| ActionError::NoReusable(name.clone()))?;
    let mut out = reusable.keyword(Member::Fields).and_then(Value::as_object).cloned().unwrap_or_default();
    if out.has(Member::Target) {
        return Err(ActionError::TargetInFields);
    }
    out.extend(fields.iter().filter(|(k, _)| *k != Member::Ref.as_str()).map(|(k, v)| (k.clone(), v.clone())));
    Ok(out)
}

/// Returns the paths of the nodes that `path` selects in document order.
fn select(doc: &Value, path: &str) -> Result<Vec<Vec<Step>>, ActionError> {
    let query =
        JsonPath::parse(path).map_err(|e| ActionError::InvalidPath { path: path.to_owned(), reason: e.to_string() })?;
    if let Some((regex, reason)) = regexes(path).into_iter().find_map(|r| regex_error(&r).map(|e| (r, e))) {
        return Err(ActionError::InvalidRegex { regex, reason });
    }
    Ok(query
        .query_located(doc)
        .locations()
        .map(|l| {
            l.iter()
                .map(|e| match e {
                    serde_json_path::PathElement::Name(n) => Step::Key((*n).to_owned()),
                    serde_json_path::PathElement::Index(i) => Step::Index(*i),
                })
                .collect()
        })
        .collect())
}

/// Returns the regexes written in the valid `JSONPath` `path`. Only `match` and `search` have a second argument: a
/// string between `,` and `)` is one.
fn regexes(path: &str) -> Vec<String> {
    let mut found = vec![];
    let mut rest = path;
    while let Some((before, string)) = rest.find(['\'', '"']).map(|i| rest.split_at(i)) {
        let quote = if string.starts_with('"') { '"' } else { '\'' };
        let mut escaped = false;
        let closes = |c| {
            let closes = !escaped && c == quote;
            escaped = !escaped && c == '\\';
            closes
        };
        let Some((text, after)) = string.split_once(quote).and_then(|(_, s)| s.split_once(closes)) else { break };
        if before.trim_end().ends_with(',') && after.trim_start().starts_with(')') {
            // The escapes are those of JSON, except for the quotes.
            let json = if quote == '\'' { text.replace("\\'", "'").replace('"', "\\\"") } else { text.to_owned() };
            found.extend(serde_json::from_str::<String>(&format!("\"{json}\"")));
        }
        rest = after;
    }
    found
}

/// Returns why `match` and `search` cannot compile `regex`. They answer "no match" then, which `!` turns into a match
/// of every node.
fn regex_error(regex: &str) -> Option<String> {
    let error = regex::Regex::new(&format!("(?R)({regex})")).err()?.to_string();
    // A syntax error also draws the regex. Its reason comes last.
    Some(error.rsplit("error: ").next().unwrap_or(&error).to_owned())
}

fn node<'d>(doc: &'d Value, path: &[Step]) -> Option<&'d Value> {
    path.iter().try_fold(doc, |v, s| match s {
        Step::Key(k) => v.get(k),
        Step::Index(i) => v.get(i),
    })
}

fn node_mut<'d>(doc: &'d mut Value, path: &[Step]) -> Option<&'d mut Value> {
    path.iter().try_fold(doc, |v, s| match s {
        Step::Key(k) => v.get_mut(k),
        Step::Index(i) => v.get_mut(i),
    })
}

/// Removes the node at `path` from the object or array containing it. The root stays.
fn remove(doc: &mut Value, path: &[Step]) {
    let Some((last, parent)) = path.split_last() else { return };
    match (node_mut(doc, parent), last) {
        (Some(Value::Object(o)), Step::Key(k)) => {
            o.shift_remove(k);
        }
        (Some(Value::Array(a)), Step::Index(i)) if *i < a.len() => {
            a.remove(*i);
        }
        _ => {}
    }
}

/// The three kinds the merge rules tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Object,
    Array,
    Primitive,
}

impl Kind {
    fn of(v: &Value) -> Self {
        match v {
            Value::Object(_) => Self::Object,
            Value::Array(_) => Self::Array,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Self::Primitive,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Object => "an object",
            Self::Array => "an array",
            Self::Primitive => "a primitive",
        })
    }
}

/// Merges `value` into a selected node. An object merges. An array gets `value` (concatenated when it is an
/// array itself, from 1.1). A primitive is replaced by a primitive. Adds to `moves` where each value that it puts
/// into the node was, under `at.0`, and where it is, under `at.1`.
fn merge_node(
    target: &mut Value,
    value: &Value,
    append_arrays: bool,
    at: (&Pointer, &Pointer),
    moves: &mut Vec<Move>,
) -> Result<(), ActionError> {
    match (target, value) {
        (Value::Array(t), Value::Array(v)) if !append_arrays => append(t, v, at, moves),
        (Value::Array(t), v) => {
            moves.push((at.0.clone(), join(at.1, &t.len().to_string())));
            t.push(v.clone());
        }
        (t, v) => merge(t, v, at, moves).map_err(ActionError::Incompatible)?,
    }
    Ok(())
}

/// Returns the recursive merge of the spec. Primitives replace, arrays concatenate and objects merge. Any other pair
/// is incompatible. Adds the moves as [`merge_node`] does.
fn merge(target: &mut Value, value: &Value, at: (&Pointer, &Pointer), moves: &mut Vec<Move>) -> Result<(), Mismatch> {
    match (target, value) {
        (Value::Object(t), Value::Object(v)) => {
            for (k, v) in v {
                let (from, to) = (join(at.0, k), join(at.1, k));
                let Some(existing) = t.get_mut(k) else {
                    t.insert(k.clone(), v.clone());
                    moves.push((from, to));
                    continue;
                };
                merge(existing, v, (&from, &to), moves).map_err(|mut m| {
                    m.keys.insert(0, k.clone());
                    m
                })?;
            }
        }
        (Value::Array(t), Value::Array(v)) => append(t, v, at, moves),
        (t, v) if Kind::of(t) == Kind::Primitive && Kind::of(v) == Kind::Primitive => {
            *t = v.clone();
            moves.push((at.0.clone(), at.1.clone()));
        }
        (t, v) => return Err(Mismatch { keys: vec![], value: Kind::of(v), target: Kind::of(t) }),
    }
    Ok(())
}

/// Appends the items of `v` to `t`, and adds to `moves` where each was, under `at.0`, and where it is, under `at.1`.
fn append(t: &mut Vec<Value>, v: &[Value], at: (&Pointer, &Pointer), moves: &mut Vec<Move>) {
    for (i, item) in v.iter().enumerate() {
        moves.push((join(at.0, &i.to_string()), join(at.1, &t.len().to_string())));
        t.push(item.clone());
    }
}
