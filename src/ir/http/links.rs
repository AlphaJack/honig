//! The links of the responses checked against the operations that they target.

use super::{LinkTarget, Location, MediaKind, Operation, Status};
use crate::ir::types::Builder;
use crate::json::{self, join};

/// Warns about a link that sets a parameter which its target operation does not have: the value is left out. A key is
/// the name of the parameter or `in.name` (`path.id`).
pub(super) fn links_name_parameters(b: &mut Builder<'_>, ops: &[Operation]) {
    let place = |l: &Location| match l {
        Location::Path => "path",
        Location::Query => "query",
        Location::Header => "header",
        Location::Cookie => "cookie",
        Location::QueryString | Location::Part => "",
    };
    for op in ops {
        for resp in &op.responses {
            let code = match resp.status {
                Status::Code(c) => c.to_string(),
                Status::Range(n) => format!("{n}XX"),
                Status::Default => "default".to_owned(),
            };
            for link in &resp.links {
                let target = ops.iter().find(|t| match &link.target {
                    LinkTarget::Id(id) => t.operation_id.as_deref() == Some(id.as_str()),
                    LinkTarget::Pointer(ptr) => t.pointer == *ptr,
                });
                let at = join(&join(&join(&join(&op.pointer, "responses"), &code), "links"), &link.name);
                // A `$response.body#/...` that reaches no property of the body would always be absent.
                let body = resp.contents.iter().find(|c| c.kind == MediaKind::Json).map(|c| &c.ty);
                let exprs = link.params.iter().map(|(k, v)| (join(&join(&at, "parameters"), k), v));
                for (ptr, v) in exprs.chain(link.request_body.iter().map(|v| (join(&at, "requestBody"), v))) {
                    let text = v.as_str().unwrap_or_default();
                    for (_, rest) in text.match_indices("$response.body#").map(|(i, _)| text.split_at(i)) {
                        let pointer = rest.trim_start_matches("$response.body#").split('}').next().unwrap_or_default();
                        let tokens: Vec<String> = pointer.split('/').skip(1).map(json::unescape_token).collect();
                        if body.is_some_and(|t| !b.pointer_reaches(t, &tokens)) {
                            b.diags.warning(
                                &ptr,
                                format!("`$response.body#{pointer}` reaches no property of the response body: the value is always absent"),
                            );
                        }
                    }
                }
                let Some(target) = target else { continue };
                for (key, _) in &link.params {
                    let has = target
                        .params
                        .iter()
                        .any(|p| p.wire == *key || format!("{}.{}", place(&p.location), p.wire) == *key);
                    if !has {
                        b.diags.warning(
                            join(&join(&at, "parameters"), key),
                            format!(
                                "the link `{}` sets `{key}`, a parameter that its target operation does not have: it is left out",
                                link.name
                            ),
                        );
                    }
                }
            }
        }
    }
}
