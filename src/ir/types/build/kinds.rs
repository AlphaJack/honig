//! The JSON kind of a type, and the unions that pick their variant by the kind of a value.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::keywords::value_kind;
use crate::ir::types::{JsonKind, Kind, Leaf, Ty, TypeDef, UnionMode};

/// Can a union whose variants have `kinds` pick its variant by the JSON kind of a value? Not when a kind is `Any` or
/// two are equal, nor with an integer and a number: an integer is a number too, and the number branch may accept one
/// that the integer branch refuses.
pub(super) fn kinds_apart(kinds: &[JsonKind]) -> bool {
    let distinct: BTreeSet<&JsonKind> = kinds.iter().collect();
    !kinds.contains(&JsonKind::Any)
        && distinct.len() == kinds.len()
        && !(distinct.contains(&JsonKind::Integer) && distinct.contains(&JsonKind::Number))
}

/// Picks the mode of a union while it is built. A variant whose type is still being built then has no kind yet, so the
/// union tries its variants in order. Once every type is built, such a union whose variants have distinct kinds picks
/// by kind, as one built later would. Repeated until nothing changes: a union's kind can depend on another union.
pub(super) fn by_kind_when_known(defs: &mut [TypeDef]) {
    loop {
        let mut known = Kinds::new(defs);
        let settle: Vec<usize> = (0..defs.len())
            .filter(|&i| {
                let Kind::Union(u) = &defs[i].kind else { return false };
                if u.mode != UnionMode::Untagged {
                    return false;
                }
                kinds_apart(&u.variants.iter().map(|v| known.of(&v.ty)).collect::<Vec<_>>())
            })
            .collect();
        if settle.is_empty() {
            return;
        }
        for i in settle {
            if let Kind::Union(u) = &mut defs[i].kind {
                u.mode = UnionMode::ByKind;
            }
        }
    }
}

pub(crate) fn kind_in(defs: &[TypeDef], ty: &Ty) -> JsonKind {
    Kinds::new(defs).of(ty)
}

/// The JSON kinds of the named types of `defs`, each found once. A union of unions asks for the kind of each type
/// again on every path to it: found afresh each time, that grows with the paths and not with the types. `known` keeps
/// the kinds that are final across calls: a builder asks once per union, and a chain of unions would walk every union
/// before it each time.
pub(crate) struct Kinds<'d> {
    defs: &'d [TypeDef],
    /// The types met so far.
    found: BTreeMap<usize, Found>,
    known: Option<&'d RefCell<Vec<Option<JsonKind>>>>,
    /// Whether the kind being found met a type still being built or a cycle: then it is not final.
    unsettled: bool,
}

/// Where finding the kind of a named type is.
#[derive(Clone, Copy)]
pub(super) enum Found {
    /// Met again while it is found, the type is on a cycle and accepts any value.
    Finding,
    Kind(JsonKind),
}

impl<'d> Kinds<'d> {
    pub(crate) fn new(defs: &'d [TypeDef]) -> Self {
        Self { defs, found: BTreeMap::new(), known: None, unsettled: false }
    }

    /// [`Kinds::new`] that loads and keeps the final kinds in `known`.
    pub(super) fn remembering(defs: &'d [TypeDef], known: &'d RefCell<Vec<Option<JsonKind>>>) -> Self {
        Self { known: Some(known), ..Self::new(defs) }
    }

    pub(crate) fn of(&mut self, ty: &Ty) -> JsonKind {
        match ty {
            Ty::Leaf(Leaf::Bool) => JsonKind::Bool,
            Ty::Leaf(Leaf::Int(_)) => JsonKind::Integer,
            Ty::Leaf(Leaf::F32 | Leaf::F64 | Leaf::Decimal | Leaf::Decimal128) => JsonKind::Number,
            Ty::Leaf(Leaf::String | Leaf::Bytes | Leaf::Binary | Leaf::Format(_)) => JsonKind::String,
            Ty::Leaf(Leaf::Any) => JsonKind::Any,
            Ty::Leaf(_) => JsonKind::Null,
            Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) => JsonKind::Array,
            Ty::Map(_) => JsonKind::Object,
            Ty::Option(t) | Ty::Indirect(t) => self.of(t),
            Ty::Named(id) => self.named(id.0),
        }
    }

    fn named(&mut self, i: usize) -> JsonKind {
        if let Some(kind) = self.known.and_then(|k| k.borrow().get(i).copied().flatten()) {
            return kind;
        }
        match self.found.get(&i).copied() {
            Some(Found::Kind(kind)) => return kind,
            Some(Found::Finding) => {
                self.unsettled = true;
                return JsonKind::Any;
            }
            None => {}
        }
        self.found.insert(i, Found::Finding);
        let outer = std::mem::replace(&mut self.unsettled, false);
        let defs = self.defs;
        let kind = match &defs[i].kind {
            Kind::Struct(_) => JsonKind::Object,
            Kind::StrEnum(_) => JsonKind::String,
            Kind::Checked(c) => self.of(&c.base),
            Kind::IntEnum(_) => JsonKind::Integer,
            Kind::Const(v) => value_kind(v),
            // A closed union whose variants share a kind has that kind. An open one accepts any value.
            Kind::Union(u) if !u.open => {
                let mut kinds = u.variants.iter().map(|v| self.of(&v.ty));
                let first = kinds.next().unwrap_or(JsonKind::Any);
                if kinds.all(|k| k == first) { first } else { JsonKind::Any }
            }
            Kind::Union(_) => JsonKind::Any,
            Kind::Pending => {
                self.unsettled = true;
                JsonKind::Any
            }
            Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => self.of(t),
        };
        self.found.insert(i, Found::Kind(kind));
        if !self.unsettled
            && let Some(known) = self.known
        {
            let mut known = known.borrow_mut();
            if known.len() <= i {
                known.resize(i + 1, None);
            }
            known[i] = Some(kind);
        }
        self.unsettled |= outer;
        kind
    }
}
