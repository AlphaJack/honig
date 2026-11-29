//! The `304 Not Modified` that a server answers to a conditional request on its own (RFC 9110 section 15.4.5).

use super::{Location, Name, Param, Resp, ResponseHeader, Status};

impl Param {
    /// Is it `If-None-Match` or `If-Modified-Since` in a header: a condition that a `304` answers?
    pub(crate) fn is_condition(&self) -> bool {
        self.location == Location::Header
            && ["if-none-match", "if-modified-since"].iter().any(|n| self.wire.eq_ignore_ascii_case(n))
    }
}

/// The headers that a `304` sends as its `200` would (RFC 9110 section 15.4.5): the validators and the caching
/// directives.
const NOT_MODIFIED_HEADERS: [&str; 5] = ["etag", "last-modified", "cache-control", "expires", "vary"];

/// Returns `responses` with `304 Not Modified` when `params` send `If-None-Match` or `If-Modified-Since` and the
/// description declares no `304`: a server answers it to such a request on its own. It has the headers of the success
/// that a `304` sends again, each optional, and no body. `variant` is the name of its variant.
pub(crate) fn with_not_modified(params: &[Param], mut responses: Vec<Resp>, variant: Name) -> Vec<Resp> {
    let not_modified = honig::http::StatusCode::NOT_MODIFIED.as_u16();
    let declared = responses.iter().any(|r| {
        r.status == Status::Code(not_modified) || r.status == Status::Range(not_modified / honig::__private::CLASS)
    });
    if declared || !params.iter().any(Param::is_condition) {
        return responses;
    }
    let success = responses.iter().find(|r| r.is_success());
    let headers = success.map_or_else(Vec::new, |r| {
        r.headers
            .iter()
            .filter(|h| NOT_MODIFIED_HEADERS.iter().any(|n| h.wire.eq_ignore_ascii_case(n)))
            .map(|h| ResponseHeader { ty: h.ty.clone().option(), ..h.clone() })
            .collect()
    });
    responses.push(Resp {
        status: Status::Code(not_modified),
        variant,
        contents: vec![],
        headers,
        doc: Some("Not Modified: the copy that the request names is current.".to_owned()),
        links: vec![],
        shared: None,
    });
    responses.sort_by_key(Resp::order);
    responses
}
