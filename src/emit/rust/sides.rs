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

/// Returns the sides that `roots` reach each type on. A subschema of a check is reached on both sides. With `spread`,
/// so is what a union, a checked type or a JSON text refers to: their own impls call both.
pub(super) fn reach(
    api: &Api,
    mut stack: Vec<(TypeId, Sides)>,
    mut subschemas: Vec<usize>,
    spread: bool,
) -> Vec<Sides> {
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
        let both = matches!(kind, Kind::JsonText(_) | Kind::Union(_) | Kind::Checked(_));
        let inner = if both && spread { Sides::BOTH } else { new };
        for t in def_types(kind) {
            push(&mut stack, t, inner);
        }
        match kind {
            Kind::Checked(c) => subschemas.extend(c.constraints.subschemas()),
            Kind::Struct(s) => subschemas.extend(s.fields.iter().flat_map(|f| f.constraints.subschemas())),
            Kind::Union(u) => subschemas.extend(u.variants.iter().flat_map(|v| v.constraints.subschemas())),
            Kind::Alias(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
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
    let reached = reach(api, stack, subschemas, true);
    reached.into_iter().map(|s| if s == Sides::NONE { Sides::BOTH } else { s }).collect()
}

/// Returns for each type whether the crate builds it, so it gets a builder: a client builds what its requests carry, a
/// server what its responses carry, and the branches and members of those. A parameter, a type that no operation
/// reaches and every type of a crate with tests count as built.
pub(super) fn built(api: &Api, opts: &crate::emit::Options) -> Vec<bool> {
    if opts.tests {
        return vec![true; api.types.defs.len()];
    }
    // `deserialize` marks a type reached, `serialize` one that the crate builds.
    let side = |builds: bool| Sides { serialize: builds, deserialize: true };
    let (stack, subschemas) = roots(api, side(opts.client.is_some()), side(opts.server.is_some()));
    reach(api, stack, subschemas, false).into_iter().map(|s| s.serialize || s == Sides::NONE).collect()
}

#[cfg(test)]
mod tests {
    use super::{Sides, built, sides};
    use crate::settings::{ClientSettings, ServerSettings};

    /// Of a server alone: a request body decodes, and so does a type that a check refers to, which also encodes. A
    /// `derives` setting that lists `Serialize` alone gives a type no operation reaches that side alone.
    #[test]
    fn a_server_decodes_requests_and_checks_both_ways() {
        let doc = crate::json::Doc::new(serde_json::json!({
            "openapi": "3.2.0",
            "paths": {"/orders": {"post": {"operationId": "createOrder",
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}},
                "responses": {"200": {"description": "Ok.", "content": {"application/json": {
                    "schema": {"$ref": "#/components/schemas/Receipt"}}}}}}}},
            "components": {"schemas": {
                "Order": {"type": "object", "properties": {"sku": {"type": "string"}}},
                "Receipt": {"type": "object", "properties": {"total": {"type": "integer"}},
                    "not": {"$ref": "#/components/schemas/Order"}},
                "Note": {"type": "object", "properties": {"text": {"type": "string"}}}
            }},
        }));
        let mut d = crate::diag::Diagnostics::default();
        let api = crate::ir::build_with(&doc, &mut d, false, false, crate::ir::names::Reserved::default(), &[], false);
        let mut opts = crate::emit::Options {
            server: Some(ServerSettings { allow_unimplemented: false }),
            client: None,
            ..crate::emit::Options::default()
        };
        opts.rust.derives = vec![("Note".to_owned(), vec!["serde::Serialize".to_owned()])];
        let found = sides(&api, &opts);
        let of = |name: &str| found[api.types.defs.iter().position(|d| d.name.key() == name).unwrap()];
        assert_eq!(of("Order"), Sides::BOTH);
        assert_eq!(of("Note"), Sides { serialize: true, deserialize: false });
    }

    /// A client builds the body that it sends and a server the one that it answers with, branches of a union included.
    /// A type that only the other side builds, as a client the `Receipt` of a response, gets no builder. A crate of
    /// both sides builds both.
    #[test]
    fn a_client_builds_requests_and_a_server_responses() {
        let doc = crate::json::Doc::new(serde_json::json!({
            "openapi": "3.2.0",
            "paths": {"/orders": {"post": {"operationId": "createOrder",
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}},
                "responses": {"200": {"description": "Ok.", "content": {"application/json": {"schema": {"oneOf": [
                    {"$ref": "#/components/schemas/Receipt"}, {"$ref": "#/components/schemas/Backorder"}]}}}}}}}},
            "components": {"schemas": {
                "Order": {"type": "object", "properties": {"sku": {"type": "string"}}},
                "Receipt": {"type": "object", "required": ["total"], "properties": {"total": {"type": "integer"}}},
                "Backorder": {"type": "object", "required": ["days"], "properties": {"days": {"type": "integer"}}}
            }},
        }));
        let mut d = crate::diag::Diagnostics::default();
        let api = crate::ir::build_with(&doc, &mut d, false, false, crate::ir::names::Reserved::default(), &[], false);
        let client = Some(ClientSettings::default());
        let server = Some(ServerSettings { allow_unimplemented: false });
        let builds = |client, server| {
            let opts = crate::emit::Options { client, server, ..crate::emit::Options::default() };
            let found = built(&api, &opts);
            ["Order", "Receipt", "Backorder"]
                .map(|name| found[api.types.defs.iter().position(|d| d.name.key() == name).unwrap()])
        };
        assert_eq!(builds(client, None), [true, false, false]);
        assert_eq!(builds(None, server), [false, true, true]);
        assert_eq!(builds(client, server), [true, true, true]);
    }
}
