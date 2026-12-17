//! The links of the responses checked against the operations that they target.

use super::{LinkTarget, Location, MediaKind, Operation, Param, Status};
use crate::ir::types::Builder;
use crate::json::{self, Member, join};

/// Warns about a link that sets a parameter which its target operation does not have: the value is left out. A key is
/// the name of the parameter or `in.name` (`path.id`).
pub(super) fn links_name_parameters(b: &mut Builder<'_>, ops: &[Operation]) {
    for op in ops {
        for resp in &op.responses {
            let code = match resp.status {
                Status::Code(c) => c.to_string(),
                Status::Range(n) => format!("{n}XX"),
                Status::Default => Member::Default.as_str().to_owned(),
            };
            for link in &resp.links {
                let target = ops.iter().find(|t| match &link.target {
                    LinkTarget::Id(id) => t.operation_id.as_deref() == Some(id.as_str()),
                    LinkTarget::Pointer(ptr) => t.pointer == *ptr,
                });
                let at = join(
                    &join(&join(&join(&op.pointer, Member::Responses.as_str()), &code), Member::Links.as_str()),
                    &link.name,
                );
                // A `$response.body#/...` that reaches no property of the body would always be absent.
                let body = resp.contents.iter().find(|c| c.kind == MediaKind::Json).map(|c| &c.ty);
                let exprs = link.params.iter().map(|(k, v)| (join(&join(&at, Member::Parameters.as_str()), k), v));
                for (ptr, v) in
                    exprs.chain(link.request_body.iter().map(|v| (join(&at, Member::RequestBody.as_str()), v)))
                {
                    let text = v.as_str().unwrap_or_default();
                    for (_, rest) in text.match_indices("$response.body#").map(|(i, _)| text.split_at(i)) {
                        let pointer = rest.trim_start_matches("$response.body#").split('}').next().unwrap_or_default();
                        let tokens: Vec<String> = pointer.split('/').skip(1).map(json::unescape_token).collect();
                        if body.is_some_and(|t| !b.pointer_reaches(t, &tokens)) {
                            b.diags.warning(
                                &ptr,
                                format!(
                                    "`$response.body#{pointer}` reaches no property of the response body: the value \
                                     is always absent. Fix the pointer"
                                ),
                            );
                        }
                    }
                }
                let Some(target) = target else { continue };
                for (key, _) in &link.params {
                    if target.link_param(key).is_none() {
                        b.diags.warning(
                            join(&join(&at, Member::Parameters.as_str()), key),
                            format!(
                                "the link `{}` sets `{key}`, a parameter that its target operation does not have: it \
                                 is left out. Remove it or fix its name",
                                link.name
                            ),
                        );
                    }
                }
            }
        }
    }
}

impl Operation {
    /// Returns the parameter that a link key refers to: `productId` or `path.productId`.
    pub(crate) fn link_param(&self, key: &str) -> Option<&Param> {
        let place =
            key.split_once('.').and_then(|(l, w)| Some((Location::of(l).filter(|l| *l != Location::QueryString)?, w)));
        let (location, wire) = place.map_or((None, key), |(l, w)| (Some(l), w));
        self.params.iter().find(|p| p.location.same_name(&p.wire, wire) && location.is_none_or(|l| l == p.location))
    }
}
