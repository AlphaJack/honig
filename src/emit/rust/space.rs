//! The type space as the Rust emitter sees it. That is the types of the IR with what only Rust output depends on.

use std::collections::BTreeMap;

use crate::ir::TypeSpace;
use crate::ir::names::shortest_first;
use crate::ir::types::{
    Format, Int, JsonKind, Kind, Leaf, Struct, Ty, TypeDef, TypeId, Union, UnionMode, all_refs, def_types, on_cycle,
};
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
    /// Which definitions [`Space::reads_text`] by `TypeId`.
    texts: Vec<bool>,
    /// The JSON kind of each definition by `TypeId`.
    kinds: Vec<JsonKind>,
    /// The rough size of each definition by `TypeId` ([`Space::approx_size`]).
    sizes: Vec<usize>,
    /// [`on_cycle`] by `TypeId`.
    cyclic: Vec<bool>,
    /// The earlier checked type of the same base and keywords that checks for each checked type, by `TypeId`.
    checked_firsts: Vec<Option<TypeId>>,
    /// The serde traits of each definition by `TypeId`: both until [`Space::set_sides`].
    sides: Vec<Sides>,
    /// Whether the crate builds each definition by `TypeId`, so it gets a builder ([`Space::builds`]).
    built: Vec<bool>,
    /// The declared type of each type that `types.rs` writes as an alias of it, by `TypeId`.
    declared: BTreeMap<TypeId, TypeId>,
}

/// The checked type that checks for each other one of the same base and keywords: see [`Space::checked_first`]. It is
/// picked from its set as an inline alias is. Keywords contain floats and so no hash: their text is the key.
fn checked_firsts(types: &TypeSpace) -> Vec<Option<TypeId>> {
    let key = |def: &TypeDef| {
        let Kind::Checked(c) = &def.kind else { return None };
        Some(format!("{:?}|{:?}", c.base, c.constraints))
    };
    let mut kept: BTreeMap<String, TypeId> = BTreeMap::new();
    for (id, def) in types.iter().filter(|(_, d)| d.rust_type.is_none()) {
        if let Some(key) = key(def) {
            let first = kept.entry(key).or_insert(id);
            *first = std::cmp::min_by_key(*first, id, |&j| shortest_first(&types.get(j).name.key()));
        }
    }
    let first = |(id, def): (TypeId, &TypeDef)| kept.get(&key(def)?).copied().filter(|&f| f != id);
    types.iter().map(first).collect()
}

/// Returns the mark of the definition `id` in `marks`, one per `TypeId`.
fn marked(marks: &[bool], id: TypeId) -> bool {
    marks.get(id.index()).copied().unwrap_or_default()
}

impl<'a> Space<'a> {
    /// Creates the view of the emitter on `types` for a crate with `libs`.
    pub(crate) fn new(types: &'a TypeSpace, libs: &'a FormatLibs) -> Self {
        let floats = reaching(types, |d| d.rust_type.is_some() || def_types(&d.kind).iter().any(|t| float_here(t)));
        let texts = reaching(types, |d| {
            d.rust_type.is_some()
                || matches!(d.kind, Kind::Checked(_))
                || def_types(&d.kind).iter().any(|t| decimal_here(t))
        });
        Self {
            types,
            libs,
            floats,
            texts,
            kinds: types.kinds(),
            sizes: def_sizes(types, libs),
            cyclic: on_cycle(&types.defs),
            checked_firsts: checked_firsts(types),
            sides: vec![Sides::BOTH; types.defs.len()],
            built: vec![true; types.defs.len()],
            declared: BTreeMap::new(),
        }
    }

    /// Sets the serde traits of each definition. An alias adds its own to the type that it aliases.
    /// An alias also adds whether the crate builds it.
    pub(crate) fn set_sides(
        &mut self,
        mut sides: Vec<Sides>,
        mut built: Vec<bool>,
        aliases: &BTreeMap<TypeId, TypeId>,
    ) {
        for (&alias, &first) in aliases {
            sides[first.index()] = sides[first.index()].or(sides[alias.index()]);
            built[first.index()] |= built[alias.index()];
        }
        self.sides = sides;
        self.built = built;
        self.declared.clone_from(aliases);
    }

    /// The type that `types.rs` declares for `id`: the type that its aliases refer to, whose name is a tuple constructor.
    pub(crate) fn declared(&self, id: TypeId) -> TypeId {
        self.declared.get(&id).copied().unwrap_or(id)
    }

    /// The serde traits of `id`.
    pub(crate) fn sides(&self, id: TypeId) -> Sides {
        self.sides[id.index()]
    }

    /// Whether the crate builds `id`: a client its requests, a server its responses.
    pub(crate) fn builds(&self, id: TypeId) -> bool {
        self.built[id.index()]
    }

    /// The earlier checked type of the same base and keywords as the checked type `id`: its checks serve `id`.
    pub(crate) fn checked_first(&self, id: TypeId) -> Option<TypeId> {
        self.checked_firsts.get(id.index()).copied().flatten()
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

    /// Returns the rough in-memory size in bytes of `ty` on a 64-bit target. It decides which response
    /// bodies are boxed.
    pub(crate) fn approx_size(&self, ty: &Ty) -> usize {
        size_in(ty, self.libs, &mut |id| self.sizes.get(id.index()).copied().unwrap_or(WORD))
    }

    /// Does `ty` contain a float anywhere (and so cannot derive `Eq`)? Your own type (`x-rust-type`) counts as one:
    /// it may not implement `Eq`.
    pub(crate) fn has_float(&self, ty: &Ty) -> bool {
        reaches(ty, float_here, &self.floats)
    }

    /// Does `ty` decode from the text of its value and not from a buffer? A `Decimal` or your own type (`x-rust-type`)
    /// may keep a number as written. A checked type would copy its part of the buffer, once per level of nesting.
    pub(crate) fn reads_text(&self, ty: &Ty) -> bool {
        reaches(ty, decimal_here, &self.texts)
    }

    /// Returns [`TypeSpace::kind_of`] with each definition's kind found once.
    pub(crate) fn kind_of(&self, ty: &Ty) -> JsonKind {
        if let Ty::Named(id) = ty {
            return self.kinds.get(id.index()).copied().unwrap_or(JsonKind::Any);
        }
        if let Ty::Option(t) | Ty::Indirect(t) = ty {
            return self.kind_of(t);
        }
        // Any other type has its kind without a definition.
        self.types.kind_of(ty)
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
fn reaching(space: &TypeSpace, own: impl Fn(&TypeDef) -> bool) -> Vec<bool> {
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
            if let Some(list) = referrers.get_mut(r.index()) {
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

fn decimal_here(ty: &Ty) -> bool {
    matches!(ty, Ty::Leaf(Leaf::Decimal | Leaf::Decimal128)) || ty.children().iter().any(decimal_here)
}

// Sizes on a 64-bit target, written out so that the generated code is the same on every host.
/// The size of a pointer, and of a variant that is boxed.
pub(crate) const WORD: usize = 8;
const COLLECTION: usize = 24;
const JSON_VALUE: usize = 32;
/// A `honig::Binary` and a `url::Url`.
const BINARY: usize = 80;
const URL: usize = 88;
/// The tag of an enum without values.
const TAG: usize = 1;
/// The largest size a definition counts as: in a chain where each struct contains the two before it, the sizes would
/// overflow.
const MAX_SIZE: usize = 1 << 20;

/// Where finding the size of a definition is.
#[derive(Clone, Copy)]
enum Size {
    Unknown,
    /// Met again while it is found, the definition is on a cycle that a `Box` breaks.
    Finding,
    Found(usize),
}

/// Returns [`Space::approx_size`] of every definition of `types`, each found once, for the reason that
/// [`TypeSpace::kinds`] gives.
fn def_sizes(types: &TypeSpace, libs: &FormatLibs) -> Vec<usize> {
    fn named(types: &TypeSpace, libs: &FormatLibs, found: &mut [Size], i: usize) -> usize {
        match found[i] {
            Size::Found(size) => return size,
            Size::Finding => return WORD,
            Size::Unknown => {}
        }
        found[i] = Size::Finding;
        let size = def_size(types, &types.defs[i], libs, &mut |id| named(types, libs, found, id.index())).min(MAX_SIZE);
        found[i] = Size::Found(size);
        size
    }
    let mut found = vec![Size::Unknown; types.defs.len()];
    (0..types.defs.len()).map(|i| named(types, libs, &mut found, i)).collect()
}

/// Is a value of `ty` an object, or an array of a fixed length that stores objects in place?
///
/// A union boxes such a variant, whatever its size: a property that the description adds later changes no type.
pub(crate) fn is_object(types: &TypeSpace, ty: &Ty) -> bool {
    let kind = |t: &Ty| if let Ty::Named(id) = t { types.defs.get(id.index()).map(|d| &d.kind) } else { None };
    let inner = ty.follow(|t| {
        if let Ty::Option(t) | Ty::Array(t, _) = t {
            return Some(t);
        }
        match kind(t)? {
            Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => Some(t),
            Kind::Checked(c) => Some(&c.base),
            Kind::Struct(_) | Kind::Union(_) | Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Pending => {
                None
            }
        }
    });
    inner.is_ok_and(|t| match (t, kind(t)) {
        (Ty::Tuple(items), _) => items.iter().any(|t| is_object(types, t)),
        (_, Some(Kind::Struct(_))) => true,
        (_, Some(Kind::Union(u))) => u.mode == UnionMode::Every,
        _ => false,
    })
}

/// Does the union have an `Other` variant? Only one that the schema leaves open does: a branch accepts any value
/// (`open`), or a kind that no variant covers is valid (`rest`).
pub(crate) const fn has_other(u: &Union) -> bool {
    u.open || u.rest
}

/// Does `Other` contain a member that the server added? Only the response type of a lenient client's tagged union does:
/// its tag matches no variant. A union with a default variant decodes an unknown tag as that variant already.
pub(crate) const fn reads_added(def: &TypeDef, u: &Union) -> bool {
    def.lenient && matches!(u.mode, UnionMode::Tagged { default: None, .. })
}

/// Returns the size of the struct `s`: its fields and the maps of the names that it does not declare.
fn struct_size(s: &Struct, libs: &FormatLibs, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    s.fields
        .iter()
        .map(|f| if f.required { size_in(&f.ty, libs, named) } else { option_size(&f.ty, libs, named) })
        .sum::<usize>()
        + if s.additional.is_some() { COLLECTION } else { 0 }
        + COLLECTION * s.patterns.len()
}

/// Returns the size of the definition `def` of `types`, with the sizes of the definitions it refers to from `named`.
fn def_size(types: &TypeSpace, def: &TypeDef, libs: &FormatLibs, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    match &def.kind {
        Kind::Struct(s) => struct_size(s, libs, named),
        // A lenient enum has `Other` with the value.
        Kind::StrEnum(_) | Kind::IntEnum(_) => {
            if def.lenient {
                COLLECTION
            } else {
                TAG
            }
        }
        // A checked type wraps its base.
        Kind::Checked(c) => size_in(&c.base, libs, named),
        Kind::Const(_) => 0,
        Kind::Union(u) => {
            // Every branch at once is a struct of them.
            if u.mode == UnionMode::Every {
                return u.variants.iter().map(|v| size_in(&v.ty, libs, named)).sum();
            }
            let stored =
                u.variants.iter().map(|v| if is_object(types, &v.ty) { WORD } else { size_in(&v.ty, libs, named) });
            // `Other` stores a JSON value.
            let other = if has_other(u) || reads_added(def, u) { JSON_VALUE } else { 0 };
            stored.max().unwrap_or(0).max(other) + WORD
        }
        Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => size_in(t, libs, named),
        Kind::Pending => WORD,
    }
}

fn size_in(ty: &Ty, libs: &FormatLibs, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    match ty {
        Ty::Leaf(Leaf::Unit) => 0,
        Ty::Leaf(Leaf::Bool | Leaf::Int(Int::I8 | Int::U8)) => size_of::<u8>(),
        Ty::Leaf(Leaf::Int(Int::I16 | Int::U16)) => size_of::<u16>(),
        Ty::Leaf(Leaf::Int(Int::I32 | Int::U32) | Leaf::F32) => size_of::<u32>(),
        Ty::Leaf(Leaf::Int(Int::I64 | Int::U64) | Leaf::F64) => size_of::<u64>(),
        Ty::Indirect(_) => WORD,
        Ty::Leaf(Leaf::Binary) => BINARY,
        Ty::Leaf(Leaf::Format(Format::Uri)) if libs.url => URL,
        Ty::Leaf(Leaf::String | Leaf::Bytes | Leaf::Format(_) | Leaf::Decimal | Leaf::Decimal128)
        | Ty::Vec(_)
        | Ty::Map(_) => COLLECTION,
        Ty::Leaf(Leaf::Any) => JSON_VALUE,
        Ty::Option(t) => option_size(t, libs, named),
        Ty::Tuple(ts) => ts.iter().map(|t| size_in(t, libs, named)).sum(),
        Ty::Array(t, n) => n * size_in(t, libs, named),
        Ty::Named(id) => named(*id),
    }
}

fn option_size(t: &Ty, libs: &FormatLibs, named: &mut dyn FnMut(TypeId) -> usize) -> usize {
    let inner = size_in(t, libs, named);
    if matches!(
        t,
        Ty::Leaf(
            Leaf::Bool
                | Leaf::String
                | Leaf::Bytes
                | Leaf::Binary
                | Leaf::Format(_)
                | Leaf::Decimal
                | Leaf::Decimal128
                | Leaf::Any
        ) | Ty::Vec(_)
            | Ty::Map(_)
            | Ty::Indirect(_)
            | Ty::Named(_)
    ) {
        inner
    } else {
        inner + WORD
    }
}

#[cfg(test)]
mod tests {
    use super::{BINARY, COLLECTION, URL, size_in, struct_size};
    use crate::ir::types::{Constraints, Format, Int, Leaf, Struct, Ty};
    use crate::settings::FormatLibs;

    /// An array is its length times its item, a struct adds a map per pattern of its property names, and the types of
    /// binary data and of the `url` library are larger than a `String`.
    #[test]
    fn sizes_add_up_their_parts() {
        let (int, mut libs) = (Ty::Leaf(Leaf::Int(Int::I32)), FormatLibs::default());
        let size = |t: &Ty, libs: &FormatLibs| size_in(t, libs, &mut |_| 0);
        assert_eq!(size(&Ty::Array(Box::new(int.clone()), 3), &libs), 12);
        assert_eq!(size(&Ty::Option(Box::new(Ty::Leaf(Leaf::Binary))), &libs), BINARY);
        let uri = Ty::Leaf(Leaf::Format(Format::Uri));
        assert_eq!(size(&uri, &libs), COLLECTION);
        libs.url = true;
        assert_eq!(size(&uri, &libs), URL);
        let patterns = vec![("^x-".to_owned(), int, Constraints::default())];
        assert_eq!(struct_size(&Struct { patterns, ..Struct::default() }, &libs, &mut |_| 0), COLLECTION);
    }
}
