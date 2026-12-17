//! Type aliases: an inline type identical to an earlier one in the same role is declared as an alias of it.

use std::collections::BTreeMap;

use super::derives::extra_derives;
use crate::emit::rust::space::Space;
use crate::ir::names::{Name, shortest_first};
use crate::ir::types::{Kind, Ty, TypeId};

/// Inlines types declared as an alias of an identical earlier one (one inline schema per operation): index to the
/// first. A schema of `components/schemas` is never one, nor does an inline one alias it.
/// An alias with derives of its own or a deprecation keeps its own declaration.
pub(crate) fn aliases(space: &Space<'_>, extra: &[(String, Vec<String>)]) -> BTreeMap<TypeId, TypeId> {
    let mut aliases = identical(space);
    aliases.retain(|&id, _| extra_derives(space.types.get(id), extra).is_none() && !space.types.get(id).deprecated);
    aliases
}

/// Returns a better name for the type that its aliases refer to: the longest ending of two words or more that most
/// aliases'
/// names share. `<Operation>Ok` envelopes that each spell out `usage` alias `OkUsage` and not the name of the first one
/// built. Bigger groups pick first. A name another type has is skipped for the next ending. When one alias is just those
/// words it is the schema they all repeat, so the group keeps its name.
pub(crate) fn shared_names(space: &Space<'_>, aliases: &BTreeMap<TypeId, TypeId>) -> Vec<(TypeId, Name)> {
    let types = space.types;
    let mut groups: BTreeMap<TypeId, Vec<TypeId>> = BTreeMap::new();
    for (&alias, &first) in aliases {
        groups.entry(first).or_insert_with(|| vec![first]).push(alias);
    }
    let mut taken = space.types.name_keys();
    let mut out = vec![];
    let mut groups: Vec<(TypeId, Vec<TypeId>)> = groups.into_iter().collect();
    groups.sort_by_key(|(first, members)| (std::cmp::Reverse(members.len()), *first));
    for (first, members) in groups {
        let words: Vec<&[String]> = members.iter().map(|&id| types.get(id).name.words()).collect();
        // Every ending of two words or more, with how many aliases end with it.
        let mut endings: BTreeMap<&[String], usize> = BTreeMap::new();
        for w in &words {
            for k in 2..=w.len() {
                *endings.entry(&w[w.len() - k..]).or_default() += 1;
            }
        }
        // The longest ending that most aliases share. One word (`Key`, `Role`) says too little to stand for them.
        let mut endings: Vec<(&[String], usize)> = endings.into_iter().filter(|(_, n)| n * 2 > members.len()).collect();
        endings.sort_by_key(|(e, n)| std::cmp::Reverse((e.len(), *n)));
        let is_member_name = |name: &Name| {
            name.key() == types.get(first).name.key()
                || members.iter().any(|&id| types.get(id).name.key() == name.key())
        };
        let Some(name) = endings
            .iter()
            .map(|(e, _)| Name::new(&e.join("_")))
            .find(|n| is_member_name(n) || !taken.contains(&n.key()))
        else {
            continue;
        };
        // An alias that is just those words is the schema the others repeat: it is not renamed.
        if is_member_name(&name) {
            continue;
        }
        taken.insert(name.key());
        out.push((first, name));
    }
    out
}

/// Maps each inline type identical to another one in the same role (the last word of their names) to the one of them
/// with the shortest name, then the first in order. Two types are identical when their kinds are.
/// References to an alias resolve to that one. So a struct of identical enums is identical too. Repeated until nothing changes.
fn identical(space: &Space<'_>) -> BTreeMap<TypeId, TypeId> {
    // Where each type points: itself, or the identical type that is kept. An index per lookup: every reference of every type
    // is looked up on every pass.
    let defs = &space.types.defs;
    let ids: Vec<TypeId> = space.types.iter().map(|(id, _)| id).collect();
    let mut first: Vec<usize> = (0..defs.len()).collect();
    // The type that each request copy was made from.
    let mut base_of: Vec<Option<usize>> = vec![None; defs.len()];
    for (base, request) in space.types.request_of.iter().enumerate() {
        if let Some(request) = request {
            base_of[request.index()] = Some(base);
        }
    }
    let last_word = |i: usize| defs[i].name.words().last().cloned().unwrap_or_default();
    // The key of each type with its hash, and the types it refers to. A pass computes again only the keys of the types
    // that refer to one whose first changed in the pass before: the others are the same text.
    let mut keys: Vec<Option<(u64, String)>> = vec![None; defs.len()];
    let mut refers: Vec<Vec<usize>> = vec![vec![]; defs.len()];
    let mut changed: Option<Vec<bool>> = None;
    loop {
        for (i, def) in defs.iter().enumerate() {
            // A schema of `components/schemas` is its own type: `Kind` and `Mode` may both be `enum: [0, 1]`.
            if def.component || def.rust_type.is_some() || matches!(def.kind, Kind::Pending | Kind::Alias(_)) {
                continue;
            }
            if changed.as_ref().is_some_and(|c| !refers[i].iter().any(|&r| c[r])) {
                continue;
            }
            let reached = std::cell::RefCell::new(vec![]);
            // References to an alias resolve to the type that is kept.
            let canon = |id: TypeId| {
                reached.borrow_mut().push(id.index());
                first.get(id.index()).map_or(id, |&f| ids[f])
            };
            // The last word of the name is the role (`type`, `usage`, `Ok`): identical types with different roles stay apart, so
            // an order's `type` does not merge with a user's `status` although both are `enum: [0, 1]`. A request copy
            // has the role of the type it was made from: every one of them ends with `Request`.
            let role = base_of[i].map_or_else(|| last_word(i), |base| format!("{} request", last_word(base)));
            // A lenient type stores what the server added (`Other`), so it is no alias of a strict one.
            let key = format!("{:?}|{:?}|{}|{role}", canonical_kind(&def.kind, &canon), def.xml, def.lenient);
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&key, &mut hasher);
            keys[i] = Some((std::hash::Hasher::finish(&hasher), key));
            refers[i] = reached.into_inner();
        }
        // Keys by their hash first: keys are long and share a long start, so ordering them by text compares that start
        // again on every step down the map. The text still decides which keys are equal.
        // Of each set of identical types the one with the shortest name, then the first in order, is kept: the order of the
        // description decides none.
        let mut seen: BTreeMap<u64, Vec<(&str, Vec<usize>)>> = BTreeMap::new();
        for (i, (hash, key)) in keys.iter().enumerate().filter_map(|(i, k)| Some((i, k.as_ref()?))) {
            let bucket = seen.entry(*hash).or_default();
            match bucket.iter_mut().find(|(k, _)| k == key) {
                Some((_, set)) => set.push(i),
                None => bucket.push((key, vec![i])),
            }
        }
        let mut next: Vec<usize> = (0..first.len()).collect();
        for set in seen.values().flatten().map(|(_, set)| set) {
            let kept = set.iter().copied().min_by_key(|&i| shortest_first(&defs[i].name.key())).unwrap_or_default();
            for &i in set {
                next[i] = kept;
            }
        }
        if next == first {
            return first
                .into_iter()
                .enumerate()
                .filter(|(i, kept)| i != kept)
                .map(|(i, kept)| (ids[i], ids[kept]))
                .collect();
        }
        changed = Some(next.iter().zip(&first).map(|(n, f)| n != f).collect());
        first = next;
    }
}

/// Returns `kind` with every named type it refers to mapped through `canon`.
fn canonical_kind(kind: &Kind, canon: &dyn Fn(TypeId) -> TypeId) -> Kind {
    let mut kind = kind.clone();
    match &mut kind {
        Kind::Struct(s) => {
            for f in &mut s.fields {
                f.ty = canonical_ty(&f.ty, canon);
            }
            if let Some(a) = &mut s.additional {
                *a = canonical_ty(a, canon);
            }
            for (_, t, _) in &mut s.patterns {
                *t = canonical_ty(t, canon);
            }
        }
        Kind::Union(u) => {
            for v in &mut u.variants {
                v.ty = canonical_ty(&v.ty, canon);
            }
        }
        Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => *t = canonical_ty(t, canon),
        Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Checked(_) | Kind::Pending => {}
    }
    kind
}

/// Returns `t` with every named type mapped through `canon`.
fn canonical_ty(t: &Ty, canon: &dyn Fn(TypeId) -> TypeId) -> Ty {
    fn canonical(t: &mut Ty, canon: &dyn Fn(TypeId) -> TypeId) {
        if let Ty::Named(id) = t {
            *id = canon(*id);
        }
        t.children_mut().iter_mut().for_each(|x| canonical(x, canon));
    }
    let mut out = t.clone();
    canonical(&mut out, canon);
    out
}
