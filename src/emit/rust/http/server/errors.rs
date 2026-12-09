//! The error bodies of the server: whether its default problem fits the description, and the media types of each.

use honig::__private::CLASS;
use honig::http::StatusCode;
use proc_macro2::{Literal, TokenStream};
use quote::quote;

use crate::emit::rust::http::shared::send_media;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::lit;
use crate::ir::Api;
use crate::ir::http::{Content, Status};
use crate::ir::media::MediaKind;
use crate::ir::types::{JsonKind, Kind, Ty};

/// Does the problem that the server sends by default fit every error body that the description declares? Then `Api`
/// has a default `error_response`, else your impl writes it, mapping each refusal to the description's body. The
/// default is RFC 9457 `problem+json`: `type`, `title`, `status`, `detail`, and `errors` for an invalid request.
pub(crate) fn default_fits(api: &Api, space: &Space<'_>) -> bool {
    (api.http.operations.iter())
        .flat_map(|op| op.responses.iter().filter(|r| has_error_body(r)))
        .all(|r| r.contents.iter().any(|c| accepts_problem(space, c, covers_bad_request(r.status))))
}

/// Does the status cover `400`, the one that adds `errors`?
fn covers_bad_request(status: Status) -> bool {
    let bad_request = StatusCode::BAD_REQUEST.as_u16();
    match status {
        Status::Code(code) => code == bad_request,
        Status::Range(class) => class == bad_request / CLASS,
        Status::Default => true,
    }
}

/// Does the content accept the default problem? Its media type is `application/problem+json` and its schema an object
/// that requires no member the problem lacks. Each member of the RFC that it declares has the RFC's type. A schema
/// that declares `errors` has its own shape of it, and a closed one refuses `errors` under a status that sends it.
fn accepts_problem(space: &Space<'_>, c: &Content, errors: bool) -> bool {
    let media = send_media(c);
    if !media.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("application/problem+json") {
        return false;
    }
    let Ty::Named(id) = &c.ty else { return false };
    let Kind::Struct(st) = &space.types.get(*id).kind else { return false };
    let open = !st.closed || st.additional.is_some();
    let sent = ["type", "title", "status", "detail"];
    let declared = |name: &str| st.fields.iter().any(|f| f.wire == name);
    let fields_fit = st.fields.iter().all(|f| match (f.wire.as_str(), space.kind_of(f.ty.non_null())) {
        ("status", JsonKind::Integer) | ("type" | "title" | "detail", JsonKind::String) => true,
        ("instance", JsonKind::String) => !f.required,
        ("status" | "type" | "title" | "detail" | "instance" | "errors", _) => false,
        _ => !f.required,
    });
    fields_fit && (open || (!errors && sent.iter().all(|m| declared(m))))
}

/// Returns a warning per required header of an error response. The server refuses some requests itself (`400` for an
/// invalid one, `401`, `406`, `415`) and cannot know the value. Such a refusal goes out without the header. A client
/// that requires it then decodes none of them.
pub(crate) fn unset_error_headers(api: &Api) -> Vec<crate::diag::Diagnostic> {
    let mut out = vec![];
    for op in &api.http.operations {
        for r in op.responses.iter().filter(|r| r.is_error()) {
            for h in r.headers.iter().filter(|h| !h.ty.is_option()) {
                out.push(crate::diag::Diagnostic::warning(
                    format!(
                        "{}/responses/{}/headers/{}",
                        op.pointer,
                        status_key(r.status),
                        crate::json::escape_token(&h.wire)
                    ),
                    "a required header of an error response: the requests that the server refuses itself (an \
                     invalid one, a missing credential) go out without it, so a client that requires it cannot decode \
                     them. Set it in a tower layer around the server",
                ));
            }
        }
    }
    out
}

/// Returns the key of a status in `responses`.
fn status_key(status: Status) -> String {
    match status {
        Status::Code(c) => c.to_string(),
        Status::Range(d) => format!("{d}XX"),
        Status::Default => "default".to_owned(),
    }
}

/// Returns an error response that declares a body.
fn has_error_body(r: &crate::ir::http::Resp) -> bool {
    r.is_error() && !r.contents.is_empty()
}

/// Returns the `error_media` of the `::honig::__private::Op` of `op`: the JSON media types that its error responses
/// declare, by status. `None` when they declare none: an error body of a handler then goes out as `application/json`.
pub(crate) fn error_media(op: &crate::ir::http::Operation) -> Option<TokenStream> {
    let by_status: Vec<(Status, TokenStream)> = op
        .responses
        .iter()
        .filter(|r| r.is_error())
        .filter_map(|r| {
            let media: Vec<Literal> =
                r.contents.iter().filter(|c| c.kind == MediaKind::Json).map(|c| lit(&c.media)).collect();
            (!media.is_empty()).then(|| (r.status, quote!(&[#(#media),*])))
        })
        .collect();
    if by_status.is_empty() {
        return None;
    }
    let (inner, reads) = status_match(&by_status, &quote!(&[]));
    let status = if reads { quote!(status) } else { quote!(_) };
    Some(quote!(error_media: |#status| #inner,))
}

/// Returns a match on the status of one operation: `answer` per declared status and `otherwise` for the rest. A status that the next broader entry already answers the
/// same way is dropped (`400` under a same-schema `4XX`). The rest share one arm per answer (`400 | 404 => ..`). The
/// flag says whether it uses `status`.
pub(crate) fn status_match(by_status: &[(Status, TokenStream)], otherwise: &TokenStream) -> (TokenStream, bool) {
    /// Status intervals per answer in first-seen order.
    type Tier<'a> = Vec<(&'a TokenStream, Vec<(u16, u16)>)>;
    fn add<'a>(tier: &mut Tier<'a>, n: &'a TokenStream, pat: (u16, u16)) {
        match tier.iter_mut().find(|(k, _)| k.to_string() == n.to_string()) {
            Some((_, pats)) => pats.push(pat),
            None => tier.push((n, vec![pat])),
        }
    }
    let same = |a: Option<&TokenStream>, b: &TokenStream| a.is_some_and(|a| a.to_string() == b.to_string());
    let default = by_status.iter().find(|(s, _)| *s == Status::Default).map(|(_, n)| n);
    let range = |d: u16| by_status.iter().find(|(s, _)| *s == Status::Range(d)).map(|(_, n)| n);
    let fallback = default.unwrap_or(otherwise);
    // Exact codes a different-answer range covers must come before the ranges;
    // every other code joins its answer's range arm.
    let mut codes: Tier<'_> = vec![];
    let mut ranges: Tier<'_> = vec![];
    for (status, n) in by_status {
        match *status {
            Status::Code(c) => {
                let covering = range(c / 100);
                if same(Some(covering.unwrap_or(fallback)), n) {
                    continue;
                }
                add(if covering.is_some() { &mut codes } else { &mut ranges }, n, (c, c));
            }
            Status::Range(d) if !same(Some(fallback), n) => {
                add(&mut ranges, n, (d * CLASS, (d + 1) * CLASS - 1));
            }
            Status::Range(_) | Status::Default => {}
        }
    }
    if codes.is_empty() && ranges.is_empty() {
        return (fallback.clone(), false);
    }
    let arms = codes.into_iter().chain(ranges).map(|(n, spans)| {
        let pats = coalesce(spans).into_iter().map(|(lo, hi)| {
            let (l, h) = (Literal::u16_unsuffixed(lo), Literal::u16_unsuffixed(hi));
            if lo == hi { quote!(#l) } else { quote!(#l..=#h) }
        });
        quote!(#(#pats)|* => #n,)
    });
    (quote!(match status { #(#arms)* _ => #fallback }), true)
}

/// Sorts and joins inclusive intervals with touching ones joined: `400..=499` and
/// `500..=599` become `400..=599` (clippy `manual_range_patterns`).
pub(crate) fn coalesce(mut spans: Vec<(u16, u16)>) -> Vec<(u16, u16)> {
    spans.sort_unstable();
    let mut out: Vec<(u16, u16)> = Vec::with_capacity(spans.len());
    for (lo, hi) in spans {
        match out.last_mut() {
            Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use proc_macro2::TokenStream;
    use quote::quote;

    use crate::ir::http::Status;

    /// The match of `by_status`, with `None` for the rest, as text.
    fn matched(by_status: &[(Status, TokenStream)]) -> (String, bool) {
        let (tokens, uses) = super::status_match(by_status, &quote!(None));
        (tokens.to_string(), uses)
    }

    /// A code that its range answers the same way is dropped. One that the range answers otherwise comes first. Codes
    /// of one answer share an arm, and a range of the fallback's answer has no arm.
    #[test]
    fn each_answer_has_one_arm_and_covered_codes_drop() {
        let (a, b) = (quote!(A), quote!(B));
        let by_status = [
            (Status::Code(400), a.clone()),
            (Status::Code(404), b.clone()),
            (Status::Code(409), b.clone()),
            (Status::Range(4), a),
            (Status::Code(503), b),
        ];
        let (text, uses) = matched(&by_status);
        assert_eq!(text, "match status { 404 | 409 => B , 400 ..= 499 => A , 503 => B , _ => None }");
        assert!(uses);
    }

    /// When every status gets the fallback, no match is written and `status` is unused.
    #[test]
    fn one_answer_for_every_status_is_no_match() {
        let by_status = [(Status::Code(404), quote!(A)), (Status::Default, quote!(A))];
        assert_eq!(matched(&by_status), (quote!(A).to_string(), false));
    }

    /// Status ranges in any order come out sorted, with overlapping and touching ones joined.
    #[test]
    fn touching_ranges_join() {
        assert_eq!(super::coalesce(vec![(500, 599), (404, 404), (400, 499), (450, 460)]), [(400, 599)]);
        assert_eq!(super::coalesce(vec![(409, 409), (401, 401)]), [(401, 401), (409, 409)]);
        assert_eq!(super::coalesce(vec![(u16::MAX, u16::MAX), (1, u16::MAX)]), [(1, u16::MAX)]);
    }
}
