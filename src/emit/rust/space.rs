//! The type space as the Rust emitter sees it. That is the types of the IR with what only Rust output depends on.

use std::collections::BTreeMap;

use crate::ir::TypeSpace;
use crate::ir::names::shortest_first;
use crate::ir::types::{Int, JsonKind, Kind, Leaf, Ty, TypeId, all_refs, def_types, on_cycle};
use crate::settings::FormatLibs;

use super::sides::Sides;

/// The types of the IR, the libraries that the target crate provides for `Leaf::Format` and which types contain a float.
pub(crate) struct Space<'a> {
    /// Every named type.
    pub types: &'a TypeSpace,
    /// Libraries the target crate provides for `Leaf::Format`.
    pub libs: &'a FormatLibs,
    /// Which definitions contain a float somewhere by `TypeId`.
    floats: Vec<bool>,
    /// Which definitions contain a `Decimal` somewhere by `TypeId`.
    decimals: Vec<bool>,
    /// The JSON kind of each definition by `TypeId`.
    kinds: Vec<JsonKind>,
    /// The rough size of each definition by `TypeId` ([`Space::approx_size`]).
    sizes: Vec<usize>,
    /// Which definitions lie on a cycle of references by `TypeId`.
    cyclic: Vec<bool>,
    /// The other type of each definition that splits by direction, by `TypeId`, and whether this one is the request's.
    twins: Vec<Option<(TypeId, bool)>>,
    /// The earlier checked type of the same base and keywords that checks for each checked type, by `TypeId`.
    checked_firsts: Vec<Option<TypeId>>,
    /// The serde traits of each definition by `TypeId`: both until [`Space::set_sides`].
    sides: Vec<Sides>,
    /// The declared type of each twin that `types.rs` writes as an alias of it, by `TypeId`.
    declared: BTreeMap<usize, usize>,
}

/// The checked type that checks for each other one of the same base and keywords: see [`Space::checked_first`]. Of
/// each set the one with the shortest name, then the first in order, checks: the order of the description decides
/// none. Keywords hold floats and so no hash: their text is the key, as for the inline twins.
fn checked_firsts(types: &TypeSpace) -> Vec<Option<TypeId>> {
    let key = |def: &crate::ir::types::TypeDef| {
        let Kind::Checked(c) = &def.kind else { return None };
        Some(format!("{:?}|{:?}", c.base, c.constraints))
    };
    let mut kept: BTreeMap<String, usize> = BTreeMap::new();
    for (i, def) in types.defs.iter().enumerate().filter(|(_, d)| d.rust_type.is_none()) {
        if let Some(key) = key(def) {
            let first = kept.entry(key).or_insert(i);
            if shortest_first(&def.name.key()) < shortest_first(&types.defs[*first].name.key()) {
                *first = i;
            }
        }
    }
    let first = |(i, def): (usize, &crate::ir::types::TypeDef)| {
        kept.get(&key(def)?).copied().filter(|first| *first != i).map(TypeId)
    };
    types.defs.iter().enumerate().map(first).collect()
}

/// The other type of each definition that splits by direction, and whether it is the request's: see [`Space::twin`].
fn twins(types: &TypeSpace) -> Vec<Option<(TypeId, bool)>> {
    let mut twins = vec![None; types.defs.len()];
    for (base, request) in types.request_of.iter().enumerate() {
        if let Some(request) = *request {
            twins[base] = Some((request, false));
            twins[request.0] = Some((TypeId(base), true));
        }
    }
    twins
}

/// Returns the mark of the definition `id` in `marks`, one per `TypeId`.
fn marked(marks: &[bool], id: TypeId) -> bool {
    marks.get(id.0).copied().unwrap_or_default()
}

impl<'a> Space<'a> {
    /// Is `t` an `x-rust-type`, a type of yours, maybe behind a `Box`?
    pub(crate) fn is_external(&self, t: &Ty) -> bool {
        match t {
            Ty::Indirect(x) => self.is_external(x),
            Ty::Named(id) => self.types.get(*id).rust_type.is_some(),
            Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Option(_) => false,
        }
    }

    /// Creates the view of the emitter on `types` for a crate with `libs`.
    pub(crate) fn new(types: &'a TypeSpace, libs: &'a FormatLibs) -> Self {
        let floats = reaching(types, |d| d.rust_type.is_some() || def_types(&d.kind).iter().any(|t| float_here(t)));
        let decimals = reaching(types, |d| def_types(&d.kind).iter().any(|t| decimal_here(t)));
        Self {
            types,
            libs,
            floats,
            decimals,
            kinds: types.kinds(),
            sizes: def_sizes(types),
            cyclic: on_cycle(&types.defs),
            twins: twins(types),
            checked_firsts: checked_firsts(types),
            sides: vec![Sides::BOTH; types.defs.len()],
            declared: BTreeMap::new(),
        }
    }

    /// Sets the serde traits of each definition. A twin declared as an alias of another adds its own to that one.
    pub(crate) fn set_sides(&mut self, mut sides: Vec<Sides>, aliases: &BTreeMap<usize, usize>) {
        for (&twin, &first) in aliases {
            sides[first] = sides[first].or(sides[twin]);
        }
        self.sides = sides;
        self.declared.clone_from(aliases);
    }

    /// The type that `types.rs` declares for `id`: the first of its twins, whose name is a tuple constructor.
    pub(crate) fn declared(&self, id: TypeId) -> TypeId {
        self.declared.get(&id.0).map_or(id, |&first| TypeId(first))
    }

    /// The serde traits of `id`.
    pub(crate) fn sides(&self, id: TypeId) -> Sides {
        self.sides[id.0]
    }

    /// The other type of `id` when it splits by direction ([`TypeSpace::split_directions`]), and whether `id` is the
    /// type of a request.
    pub(crate) fn twin(&self, id: TypeId) -> Option<(TypeId, bool)> {
        self.twins.get(id.0).copied().flatten()
    }

    /// The earlier checked type of the same base and keywords as the checked type `id`: its checks serve `id`.
    pub(crate) fn checked_first(&self, id: TypeId) -> Option<TypeId> {
        self.checked_firsts.get(id.0).copied().flatten()
    }

    /// Returns `ty` with every alias in it replaced by the type that it names: `Vec<Sku>` is `Vec<String>` when
    /// `Sku` is an alias of `String`.
    pub(crate) fn expanded(&self, ty: &Ty) -> Ty {
        let mut t = self.types.unalias(ty).clone();
        for child in t.children_mut() {
            let e = self.expanded(child);
            *child = e;
        }
        t
    }

    /// Do no two of `tys` expand to one type ([`Space::expanded`])? Then two arguments of them cannot swap: whatever
    /// order the description gives them, a swap is a type error.
    pub(crate) fn distinct(&self, tys: &[&Ty]) -> bool {
        let all: Vec<Ty> = tys.iter().map(|t| self.expanded(t)).collect();
        all.iter().enumerate().all(|(i, a)| all.iter().skip(i + 1).all(|b| a != b))
    }

    /// Does the definition `id` lie on a cycle of references: can a value of it contain another?
    pub(crate) fn cyclic(&self, id: TypeId) -> bool {
        marked(&self.cyclic, id)
    }

    /// Returns the rough in-memory size in bytes of `ty` on a 64-bit target. It decides which enum variants to box
    /// (`clippy::large_enum_variant`).
    pub(crate) fn approx_size(&self, ty: &Ty) -> usize {
        size_in(ty, &mut |id| self.sizes.get(id.0).copied().unwrap_or(WORD))
    }

    /// Does `ty` contain a float anywhere (and so cannot derive `Eq`)? Your own type (`x-rust-type`) counts as one:
    /// it may not implement `Eq`.
    pub(crate) fn has_float(&self, ty: &Ty) -> bool {
        reaches(ty, float_here, &self.floats)
    }

    /// Resolves aliases and wrappers down to the JSON kind on the wire, as [`TypeSpace::kind_of`] does with each
    /// definition's kind found once.
    pub(crate) fn kind_of(&self, ty: &Ty) -> JsonKind {
        if let Ty::Named(id) = ty {
            return self.kinds.get(id.0).copied().unwrap_or(JsonKind::Any);
        }
        if let Ty::Option(t) | Ty::Indirect(t) = ty {
            return self.kind_of(t);
        }
        // Any other type has its kind without a definition.
        self.types.kind_of(ty)
    }

    /// Does `ty` contain a `Decimal` anywhere? A union that does decodes from the JSON text: a buffered number is an
    /// `f64`.
    pub(crate) fn has_decimal(&self, ty: &Ty) -> bool {
        reaches(ty, decimal_here, &self.decimals)
    }
}

/// Is `ty` itself `here`, or does it refer to a definition that `marks` marks?
fn reaches(ty: &Ty, here: fn(&Ty) -> bool, marks: &[bool]) -> bool {
    let mut refs = vec![];
    all_refs(ty, &mut refs);
    here(ty) || refs.iter().any(|id| marked(marks, *id))
}

/// Returns for every definition whether it or a definition that it reaches is `own`: first those that are and then
/// whatever refers to them. Each definition is visited once. Asking each definition alone walks all that it reaches.
/// That is O(n^2) on long `$ref` chains, and a union of n branches that each reach the ones before asks n times.
fn reaching(space: &TypeSpace, own: impl Fn(&crate::ir::types::TypeDef) -> bool) -> Vec<bool> {
    let mut found = vec![false; space.defs.len()];
    let mut referrers: Vec<Vec<usize>> = vec![vec![]; space.defs.len()];
    let mut pending = vec![];
    for (i, d) in space.defs.iter().enumerate() {
        if own(d) {
            found[i] = true;
            pending.push(i);
        }
        let mut refs = vec![];
        for t in def_types(&d.kind) {
            all_refs(t, &mut refs);
        }
        for r in refs {
            if let Some(list) = referrers.get_mut(r.0) {
                list.push(i);
            }
        }
    }
    while let Some(i) = pending.pop() {
        for &r in referrers.get(i).into_iter().flatten() {
            if !found[r] {
                found[r] = true;
                pending.push(r);
            }
        }
    }
    found
}

/// Returns whether `ty` contains a float itself. Named types that it refers to do not count.
fn float_here(ty: &Ty) -> bool {
    matches!(ty, Ty::Leaf(Leaf::F32 | Leaf::F64)) || ty.children().iter().any(float_here)
}

/// Returns whether `ty` contains a `Decimal` itself. Named types that it refers to do not count.
fn decimal_here(ty: &Ty) -> bool {
    matches!(ty, Ty::Leaf(Leaf::Decimal | Leaf::Decimal128)) || ty.children().iter().any(decimal_here)
}

/// The size of a pointer, and of a variant that is boxed.
pub(crate) const WORD: usize = 8;
const COLLECTION: usize = 24;
const JSON_VALUE: usize = 32;

/// Where finding the size of a definition is.
#[derive(Clone, Copy)]
enum Size {
    Unknown,
    /// Met again while it is found, the definition is on a cycle that a `Box` breaks.
    Finding,
    Found(usize),
}

/// Returns [`Space::approx_size`] of every definition of `types`, each found once. A union of unions asks for the size
/// of each type again on every path to it: found afresh each time, that grows with the paths and not with the types.
fn def_sizes(types: &TypeSpace) -> Vec<usize> {
    fn named(types: &TypeSpace, found: &mut [Size], i: usize) -> usize {
        match found[i] {
            Size::Found(size) => return size,
            Size::Finding => return WORD,
            Size::Unknown => {}
        }
        found[i] = Size::Finding;
        let size = def_size(&types.defs[i].kind, &mut |id| named(types, found, id.0));
        found[i] = Size::Found(size);
        size
    }
    let mut found = vec![Size::Unknown; types.defs.len()];
    (0..types.defs.len()).map(|i| named(types, &mut found, i)).collect()
}

/// Returns the size of a definition of kind `kind`, with the sizes of the definitions it refers to from `named`.
fn def_size(kind: &Kind, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    match kind {
        Kind::Struct(s) => {
            s.fields
                .iter()
                .map(|f| if f.required { size_in(&f.ty, named) } else { option_size(&f.ty, named) })
                .sum::<usize>()
                + if s.additional.is_some() { COLLECTION } else { 0 }
                + COLLECTION * s.patterns.len()
        }
        Kind::StrEnum(_) | Kind::IntEnum(_) => COLLECTION,
        // A checked type wraps its base.
        Kind::Checked(c) => size_in(&c.base, named),
        Kind::Const(_) => 0,
        Kind::Union(u) => u.variants.iter().map(|v| size_in(&v.ty, named)).max().unwrap_or(0).max(JSON_VALUE) + WORD,
        Kind::Alias(t) | Kind::Newtype(t) => size_in(t, named),
        Kind::Pending => WORD,
    }
}

fn size_in(ty: &Ty, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    match ty {
        Ty::Leaf(Leaf::Unit) => 0,
        Ty::Leaf(Leaf::Bool | Leaf::Int(Int::I8 | Int::U8)) => size_of::<u8>(),
        Ty::Leaf(Leaf::Int(Int::I16 | Int::U16)) => size_of::<u16>(),
        Ty::Leaf(Leaf::Int(Int::I32 | Int::U32) | Leaf::F32) => size_of::<u32>(),
        Ty::Leaf(Leaf::Int(Int::I64 | Int::U64) | Leaf::F64) => size_of::<u64>(),
        Ty::Indirect(_) => WORD,
        Ty::Leaf(Leaf::String | Leaf::Bytes | Leaf::Binary | Leaf::Format(_) | Leaf::Decimal | Leaf::Decimal128)
        | Ty::Vec(_)
        | Ty::Map(_) => COLLECTION,
        Ty::Leaf(Leaf::Any) => JSON_VALUE,
        Ty::Option(t) => option_size(t, named),
        Ty::Tuple(ts) => ts.iter().map(|t| size_in(t, named)).sum(),
        Ty::Array(t, n) => n * size_in(t, named),
        Ty::Named(id) => named(*id),
    }
}

fn option_size(t: &Ty, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    let inner = size_in(t, named);
    if matches!(
        t,
        Ty::Leaf(Leaf::String | Leaf::Bytes | Leaf::Binary | Leaf::Format(_))
            | Ty::Vec(_)
            | Ty::Map(_)
            | Ty::Indirect(_)
            | Ty::Named(_)
    ) {
        inner
    } else {
        inner + WORD
    }
}
