//! Which serde traits the generated code calls on each type: a client encodes requests and decodes responses, a server
//! the opposite.

use crate::ir::Api;
use crate::ir::types::{Kind, Ty, TypeId, all_refs, def_types};

/// The serde traits that a type implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sides {
    pub(crate) serialize: bool,
    pub(crate) deserialize: bool,
}

impl Sides {
    pub(crate) const BOTH: Self = Self { serialize: true, deserialize: true };
    pub(crate) const NONE: Self = Self { serialize: false, deserialize: false };

    /// The serde traits by name: `Serialize`, then `Deserialize`.
    pub(crate) fn traits(self) -> Vec<proc_macro2::Ident> {
        let named = [(self.serialize, "Serialize"), (self.deserialize, "Deserialize")];
        named.into_iter().filter(|(on, _)| *on).map(|(_, name)| quote::format_ident!("{name}")).collect()
    }

    pub(crate) const fn or(self, other: Self) -> Self {
        Self { serialize: self.serialize || other.serialize, deserialize: self.deserialize || other.deserialize }
    }

    const fn without(self, other: Self) -> Self {
        Self { serialize: self.serialize && !other.serialize, deserialize: self.deserialize && !other.deserialize }
    }
}

/// Pushes each type that `t` refers to with `sides`.
fn push(stack: &mut Vec<(TypeId, Sides)>, t: &Ty, sides: Sides) {
    let mut ids = vec![];
    all_refs(t, &mut ids);
    stack.extend(ids.into_iter().map(|id| (id, sides)));
}

/// Returns the types that the operations refer to with their sides: `request` for a body, `response` for a response
/// and its headers, both for a parameter (links read it). Also the subschemas that the checks of a parameter decode.
pub(super) fn roots(api: &Api, request: Sides, response: Sides) -> (Vec<(TypeId, Sides)>, Vec<usize>) {
    let (mut stack, mut subschemas) = (vec![], vec![]);
    for op in &api.http.operations {
        op.params.iter().for_each(|p| push(&mut stack, &p.ty, Sides::BOTH));
        op.body.iter().flat_map(|b| &b.contents).for_each(|c| push(&mut stack, &c.ty, request));
        let headers = op.responses.iter().flat_map(|r| &r.headers).map(|h| &h.ty);
        let contents = op.responses.iter().flat_map(|r| &r.contents).map(|c| &c.ty);
        contents.chain(headers).for_each(|t| push(&mut stack, t, response));
        subschemas.extend(op.params.iter().flat_map(|p| p.constraints.subschemas()));
    }
    (stack, subschemas)
}

/// Returns the sides that `roots` reach each type on. A subschema of a check is reached on both sides, and so is what
/// a union, a checked type or a JSON text refers to: their own impls call both.
pub(super) fn reach(api: &Api, mut stack: Vec<(TypeId, Sides)>, mut subschemas: Vec<usize>) -> Vec<Sides> {
    let mut reached = vec![Sides::NONE; api.types.defs.len()];
    let mut seen = vec![false; api.types.subschemas.len()];
    loop {
        if let Some(i) = subschemas.pop() {
            if !std::mem::replace(&mut seen[i], true) {
                let (t, c) = &api.types.subschemas[i];
                push(&mut stack, t, Sides::BOTH);
                subschemas.extend(c.subschemas());
            }
            continue;
        }
        let Some((id, sides)) = stack.pop() else { break };
        let new = sides.without(reached[id.0]);
        if new == Sides::NONE {
            continue;
        }
        reached[id.0] = reached[id.0].or(new);
        let def = &api.types.defs[id.0];
        let kind = &def.kind;
        let both = def.json_string || matches!(kind, Kind::Union(_) | Kind::Checked(_));
        let inner = if both { Sides::BOTH } else { new };
        for t in def_types(kind) {
            push(&mut stack, t, inner);
        }
        match kind {
            Kind::Checked(c) => subschemas.extend(c.constraints.subschemas()),
            Kind::Struct(s) => subschemas.extend(s.fields.iter().flat_map(|f| f.constraints.subschemas())),
            Kind::Union(u) => subschemas.extend(u.variants.iter().flat_map(|v| v.constraints.subschemas())),
            Kind::Alias(_)
            | Kind::Newtype(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Const(_)
            | Kind::Pending => {}
        }
    }
    reached
}

/// Returns the sides of each type, by `TypeId`.
///
/// A request body is encoded by the client and decoded by the server. A response takes both: its `Display` writes it
/// as JSON ([`roots`]). A type that a `derives` setting gives `Serialize` or `Deserialize` takes that side, and the
/// types it refers to with it. With `tests` or with no operation reaching it, a type takes both.
pub(super) fn sides(api: &Api, opts: &crate::emit::Options) -> Vec<Sides> {
    if opts.tests {
        return vec![Sides::BOTH; api.types.defs.len()];
    }
    let request = Sides { serialize: opts.client.is_some(), deserialize: opts.server.is_some() };
    let (mut stack, subschemas) = roots(api, request, Sides::BOTH);
    for (i, def) in api.types.defs.iter().enumerate() {
        let name = super::names::type_name(&def.name);
        let listed = opts.rust.derives.iter().filter(|(key, _)| key == "*" || *key == name).flat_map(|(_, list)| list);
        let mut sides = Sides::NONE;
        for last in listed.filter_map(|path| path.rsplit("::").next()) {
            sides.serialize |= last == "Serialize";
            sides.deserialize |= last == "Deserialize";
        }
        stack.push((TypeId(i), sides));
    }
    let reached = reach(api, stack, subschemas);
    reached.into_iter().map(|s| if s == Sides::NONE { Sides::BOTH } else { s }).collect()
}
