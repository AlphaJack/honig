//! Breaking reference cycles: a type that contains itself by value is boxed where the cycle closes.

use super::{Access, Kind, Presence, Ty, TypeDef, TypeId, TypeSpace};

/// Collects the direct (by-value) references from a type expression. `Vec` and `Map`
/// already allocate. So they do not count.
pub(crate) fn direct_refs(ty: &Ty, out: &mut Vec<TypeId>) {
    if let Ty::Named(id) = ty {
        out.push(*id);
    }
    if !ty.allocates() {
        ty.children().iter().for_each(|t| direct_refs(t, out));
    }
}

/// Keeps the fields of `kind` that travel in `keep`'s direction (with the
/// both-ways ones); those of that direction are required as the schema says.
pub(crate) fn direction(kind: Kind, keep: Access) -> Kind {
    match kind {
        Kind::Struct(mut s) => {
            s.fields.retain(|f| f.access == Access::ReadWrite || f.access == keep);
            for f in s.fields.iter_mut().filter(|f| f.access == keep) {
                f.required = f.presence == Presence::Required || f.default.is_some();
            }
            Kind::Struct(s)
        }
        other @ (Kind::StrEnum(_)
        | Kind::IntEnum(_)
        | Kind::Union(_)
        | Kind::Alias(_)
        | Kind::Newtype(_)
        | Kind::JsonText(_)
        | Kind::Const(_)
        | Kind::Checked(_)
        | Kind::Pending) => other,
    }
}

/// Visits every type expression of a definition as mutable.
pub(crate) fn map_kind(kind: &mut Kind, f: &dyn Fn(&mut Ty)) {
    match kind {
        Kind::Struct(s) => {
            s.fields.iter_mut().for_each(|x| f(&mut x.ty));
            if let Some(a) = &mut s.additional {
                f(a);
            }
            s.patterns.iter_mut().for_each(|(_, t, _)| f(t));
        }
        Kind::Union(u) => u.variants.iter_mut().for_each(|v| f(&mut v.ty)),
        Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => f(t),
        Kind::Checked(c) => f(&mut c.base),
        Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Pending => {}
    }
}

/// Points named types at their request type where they have one.
pub(crate) fn map_named(ty: &mut Ty, request_of: &[Option<TypeId>]) {
    if let Ty::Named(id) = ty
        && let Some(Some(r)) = request_of.get(id.0)
    {
        *id = *r;
    }
    ty.children_mut().iter_mut().for_each(|t| map_named(t, request_of));
}

/// Replaces each named type that has a type in `targets` with that type.
pub(crate) fn inline(ty: &mut Ty, targets: &[Option<Ty>]) {
    if let Ty::Named(id) = ty
        && let Some(Some(t)) = targets.get(id.0)
    {
        *ty = t.clone();
    }
    ty.children_mut().iter_mut().for_each(|t| inline(t, targets));
}

pub(crate) fn all_refs(ty: &Ty, out: &mut Vec<TypeId>) {
    if let Ty::Named(id) = ty {
        out.push(*id);
    }
    ty.children().iter().for_each(|t| all_refs(t, out));
}

pub(crate) fn def_types(kind: &Kind) -> Vec<&Ty> {
    match kind {
        Kind::Struct(s) => s
            .fields
            .iter()
            .map(|f| &f.ty)
            .chain(s.additional.iter())
            .chain(s.patterns.iter().map(|(_, t, _)| t))
            .collect(),
        Kind::Union(u) => u.variants.iter().map(|v| &v.ty).collect(),
        Kind::Alias(t) | Kind::Newtype(t) | Kind::JsonText(t) => vec![t],
        Kind::Checked(c) => vec![&c.base],
        Kind::StrEnum(_) | Kind::IntEnum(_) | Kind::Const(_) | Kind::Pending => vec![],
    }
}

/// Runs Tarjan SCC over `edges` and returns the component index per node.
pub(crate) fn scc(n: usize, edges: &[Vec<usize>]) -> Vec<usize> {
    struct S<'a> {
        edges: &'a [Vec<usize>],
        index: Vec<Option<usize>>,
        low: Vec<usize>,
        on: Vec<bool>,
        stack: Vec<usize>,
        comp: Vec<usize>,
        next: usize,
        ncomp: usize,
    }
    fn visit(s: &mut S<'_>, v: usize) {
        // Iterative to survive deep graphs.
        let mut work = vec![(v, 0usize)];
        s.index[v] = Some(s.next);
        s.low[v] = s.next;
        s.next += 1;
        s.stack.push(v);
        s.on[v] = true;
        while let Some(&mut (u, ref mut i)) = work.last_mut() {
            if *i < s.edges[u].len() {
                let w = s.edges[u][*i];
                *i += 1;
                if s.index[w].is_none() {
                    s.index[w] = Some(s.next);
                    s.low[w] = s.next;
                    s.next += 1;
                    s.stack.push(w);
                    s.on[w] = true;
                    work.push((w, 0));
                } else if s.on[w] {
                    s.low[u] = s.low[u].min(s.index[w].unwrap_or(s.low[u]));
                }
            } else {
                work.pop();
                if let Some(&(p, _)) = work.last() {
                    s.low[p] = s.low[p].min(s.low[u]);
                }
                if Some(s.low[u]) == s.index[u] {
                    while let Some(w) = s.stack.pop() {
                        s.on[w] = false;
                        s.comp[w] = s.ncomp;
                        if w == u {
                            break;
                        }
                    }
                    s.ncomp += 1;
                }
            }
        }
    }
    let mut s = S {
        edges,
        index: vec![None; n],
        low: vec![0; n],
        on: vec![false; n],
        stack: vec![],
        comp: vec![0; n],
        next: 0,
        ncomp: 0,
    };
    for v in 0..n {
        if s.index[v].is_none() {
            visit(&mut s, v);
        }
    }
    s.comp
}

/// Returns which definitions lie on a cycle of references, through a field, a branch, a list or a map alike.
pub(crate) fn on_cycle(defs: &[TypeDef]) -> Vec<bool> {
    let full: Vec<Vec<usize>> = (defs.iter())
        .map(|d| {
            let mut out = vec![];
            for t in def_types(&d.kind) {
                all_refs(t, &mut out);
            }
            out.into_iter().map(|t| t.0).collect()
        })
        .collect();
    let comp = scc(defs.len(), &full);
    let mut size = vec![0usize; defs.len()];
    for c in &comp {
        size[*c] += 1;
    }
    (0..defs.len()).map(|i| size[comp[i]] > 1 || full[i].contains(&i)).collect()
}

pub(crate) fn break_cycles(space: &mut TypeSpace) {
    let n = space.defs.len();
    // Aliases that are part of any cycle cannot be `type` aliases.
    let cyclic = on_cycle(&space.defs);
    for (def, cyclic) in space.defs.iter_mut().zip(cyclic) {
        if cyclic && let Kind::Alias(t) = &def.kind {
            def.kind = Kind::Newtype(t.clone());
        }
    }
    // Box every by-value edge inside a strongly connected component.
    let direct: Vec<Vec<usize>> = space
        .defs
        .iter()
        .map(|d| {
            let mut out = vec![];
            for t in def_types(&d.kind) {
                direct_refs(t, &mut out);
            }
            out.into_iter().map(|t| t.0).collect()
        })
        .collect();
    let comp = scc(n, &direct);
    for i in 0..n {
        let c = comp[i];
        let box_if = |ty: &mut Ty| box_edges(ty, &|t: TypeId| comp[t.0] == c);
        match &mut space.defs[i].kind {
            Kind::Struct(s) => s.fields.iter_mut().for_each(|f| box_if(&mut f.ty)),
            Kind::Union(u) => u.variants.iter_mut().for_each(|v| box_if(&mut v.ty)),
            Kind::Newtype(t) | Kind::JsonText(t) => box_if(t),
            Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Alias(_)
            | Kind::Const(_)
            | Kind::Checked(_)
            | Kind::Pending => {}
        }
    }
}

pub(crate) fn box_edges(ty: &mut Ty, same: &dyn Fn(TypeId) -> bool) {
    if let Ty::Named(id) = *ty
        && same(id)
    {
        *ty = Ty::Indirect(Box::new(Ty::Named(id)));
    } else if !ty.allocates() {
        ty.children_mut().iter_mut().for_each(|t| box_edges(t, same));
    }
}

#[cfg(test)]
mod tests {
    /// Nodes on one cycle share a component and every other node has its own: 0 and 1 refer to each other, 2 to
    /// itself, 3 to 0.
    #[test]
    fn a_cycle_is_one_component() {
        let comp = super::scc(5, &[vec![1], vec![0], vec![2], vec![0], vec![]]);
        assert_eq!(comp[0], comp[1]);
        let others = [comp[0], comp[2], comp[3], comp[4]];
        assert!(others.iter().enumerate().all(|(i, c)| !others[i + 1..].contains(c)), "{comp:?}");
    }

    /// A chain far deeper than the call stack takes is no recursion.
    #[test]
    fn a_long_chain_is_no_recursion() {
        let n = 1_000_000;
        let edges: Vec<Vec<usize>> = (0..n).map(|i| if i + 1 < n { vec![i + 1] } else { vec![0] }).collect();
        let comp = super::scc(n, &edges);
        assert!(comp.iter().all(|c| *c == comp[0]), "one ring");
    }

    /// Every node gets an index of its own: a cycle reached through a chain is one component and the chain is not.
    #[test]
    fn a_cycle_at_the_end_of_a_chain_is_one_component() {
        let comp = super::scc(4, &[vec![1], vec![2], vec![3], vec![2]]);
        assert_eq!(comp[2], comp[3]);
        assert!(comp[0] != comp[1] && comp[1] != comp[2] && comp[0] != comp[2], "{comp:?}");
    }

    /// A cycle through `Option`s is boxed: an `Option` stores its value in place.
    #[test]
    fn a_cycle_through_options_is_boxed() {
        use serde_json::json;

        use crate::diag::Diagnostics;
        use crate::ir::names::{Name, Reserved};
        use crate::ir::types::{Builder, Kind, Ty};
        use crate::json::Doc;
        let nullable = |to: &str| {
            json!({"type": "object", "required": ["next"], "properties": {
            "next": {"anyOf": [{"$ref": format!("#/components/schemas/{to}")}, {"type": "null"}]}}})
        };
        let doc =
            Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": {"A": nullable("B"), "B": nullable("A")}}}));
        let mut d = Diagnostics::default();
        let mut b = Builder::new(&doc, &mut d, Reserved::default());
        b.components();
        let space = b.finish();
        let a = space.defs.iter().find(|d| d.name == Name::new("A")).expect("A");
        let Kind::Struct(s) = &a.kind else { panic!("a struct") };
        let Ty::Option(inner) = &s.fields[0].ty else { panic!("{:?}", s.fields[0].ty) };
        assert!(matches!(**inner, Ty::Indirect(_)), "{inner:?}");
    }
}
