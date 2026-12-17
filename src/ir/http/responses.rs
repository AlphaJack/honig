//! The responses of an operation: their status codes, headers and links.

use std::collections::BTreeSet;

use honig::__private::{class, reason};
use serde_json::Value;

use super::contents::contents;
use super::examples::examples_of;
use super::{HeaderCodec, HeaderName, Link, LinkTarget, Resp, ResponseHeader, Site, Status};
use crate::ir::media::MediaKind;
use crate::ir::names::{Name, reserved, unique, unique_sorted};
use crate::ir::refs::resolve_value;
use crate::ir::types::{Builder, doc_of};
use crate::json;
use crate::json::{Fields, Member, Pointer, join};

/// Returns `default`, `2XX` or `404`. Anything else is not a response key.
fn status_of(code: &str) -> Option<Status> {
    if code == Member::Default.as_str() {
        return Some(Status::Default);
    }
    if let Ok(c) = code.parse::<u16>() {
        return Some(Status::Code(c));
    }
    let digit = code.strip_suffix("XX").or_else(|| code.strip_suffix("xx"))?;
    (digit.len() == 1).then(|| digit.parse().ok().map(Status::Range)).flatten()
}

/// Returns the `links` of a response with `$ref`s followed. Links without a local target are dropped.
fn links(b: &Builder<'_>, r: &Value, rptr: &Pointer) -> Vec<Link> {
    let Some(Value::Object(ls)) = r.keyword(Member::Links) else { return vec![] };
    ls.iter()
        .filter(|(k, _)| !k.starts_with("x-"))
        .filter_map(|(name, l)| {
            let (l, _) = resolve_value(b, l, &join(&join(rptr, Member::Links.as_str()), name))?;
            let target = if let Some(id) = l.keyword(Member::OperationId).and_then(Value::as_str) {
                LinkTarget::Id(id.to_owned())
            } else {
                let r = l.keyword(Member::OperationRef).and_then(Value::as_str)?;
                LinkTarget::Pointer(Pointer::from_escaped(json::percent_decode(b.doc.local_pointer(r)?.as_str())))
            };
            let params = match l.keyword(Member::Parameters) {
                Some(Value::Object(ps)) => ps.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                _ => vec![],
            };
            Some(Link {
                name: name.clone(),
                doc: doc_of(&l),
                target,
                params,
                request_body: l.keyword(Member::RequestBody).cloned(),
                server: l.pointer("/server/url").and_then(Value::as_str).map(String::from),
            })
        })
        .collect()
}

/// Returns responses: explicit codes, then ranges and then default. `responses` is optional since 3.1. Without any
/// there is one `default` without a body. The handler then picks the status.
pub(super) fn responses(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name) -> Vec<Resp> {
    let mut out = vec![];
    let rs = site.op.keyword(Member::Responses).and_then(Value::as_object);
    let mut taken = BTreeSet::new();
    for (code, r) in rs.into_iter().flatten().filter(|(k, _)| !k.starts_with("x-")) {
        let Some(status) = status_of(code) else { continue };
        let Some((r, rptr)) = resolve_value(b, r, &join(&join(site.op_ptr, Member::Responses.as_str()), code)) else {
            continue;
        };
        let variant = match status {
            Status::Code(c) => status_name(c),
            Status::Range(n) => range_name(n),
            Status::Default => Name::new("Default"),
        };
        let variant = unique(variant, &mut taken);
        let mut contents = contents(b, &r, &rptr, &prefix.and(&variant));
        for c in &mut contents {
            c.response = true;
        }
        let headers = response_headers(b, &r, &rptr, &prefix.and(&variant));
        // 3.2 `summary` leads; `description` follows as the body of the doc.
        let text = |k| json::string(&r, k);
        let doc = match (text(Member::Summary), text(Member::Description)) {
            (Some(s), Some(d)) if !d.is_empty() && d != s => Some(format!("{s}\n\n{d}")),
            (Some(s), _) => Some(s),
            (None, d) => d,
        };
        let links = links(b, &r, &rptr);
        let shared = rptr.component_key(Member::Responses).map(|n| Name::new(&n));
        out.push(Resp { status, variant, contents, headers, doc, links, shared });
    }
    if out.is_empty() {
        let variant = Name::new("Default");
        out.push(Resp {
            status: Status::Default,
            variant,
            contents: vec![],
            headers: vec![],
            doc: None,
            links: vec![],
            shared: None,
        });
    }
    out.sort_by_key(Resp::order);
    out
}

fn response_headers(b: &mut Builder<'_>, r: &Value, rptr: &Pointer, prefix: &Name) -> Vec<ResponseHeader> {
    let mut taken = reserved(&["status", "body"]);
    let mut out = vec![];
    let Some(Value::Object(hs)) = r.keyword(Member::Headers) else { return out };
    for (hname, h) in hs.iter().filter(|(n, _)| !n.eq_ignore_ascii_case("content-type")) {
        let Some((h, hptr)) = resolve_value(b, h, &join(&join(rptr, Member::Headers.as_str()), hname)) else {
            continue;
        };
        // `content` (one media type) instead of `schema`. The header carries
        // the encoding of that media type typed by its schema. JSON is
        // written as JSON text. Other media types (`text/plain`) carry the
        // text of the value itself as the `simple` style does.
        let media =
            h.keyword(Member::Content).and_then(Value::as_object).and_then(|m| m.iter().next()).and_then(|(m, mo)| {
                let (mo, mptr) = resolve_value(b, mo, &join(&join(&hptr, Member::Content.as_str()), m))?;
                Some((m.clone(), mo, mptr))
            });
        let codec = match media.as_ref().map(|(m, ..)| MediaKind::of(m)) {
            Some(MediaKind::Json) => HeaderCodec::Json,
            Some(MediaKind::Linkset) => HeaderCodec::Linkset,
            Some(_) | None => {
                HeaderCodec::Simple { explode: h.keyword(Member::Explode).and_then(Value::as_bool).unwrap_or(false) }
            }
        };
        let (s, sptr) = match &media {
            Some((_, mo, mptr)) => (json::schema(mo), join(mptr, Member::Schema.as_str())),
            None => (json::schema(&h), join(&hptr, Member::Schema.as_str())),
        };
        let required = json::flag(&h, Member::Required);
        let ty = b.ty(&s, &sptr, &prefix.and(&Name::new(hname)));
        out.push(ResponseHeader {
            name: Name::new(hname),
            wire: HeaderName::new(hname),
            ty: if required { ty } else { ty.option() },
            codec,
            doc: json::string(&h, Member::Description),
            deprecated: h.keyword(Member::Deprecated) == Some(&Value::Bool(true)),
            examples: examples_of(b, &h, &hptr, false),
        });
    }
    let names =
        unique_sorted(out.iter().map(|x| (x.name.clone(), (x.wire.len(), x.wire.to_string()))).collect(), &mut taken);
    for (x, n) in out.iter_mut().zip(names) {
        x.name = n;
    }
    out
}

/// Returns the variant name of a status code: its RFC 9110 reason phrase (`NotFound`), or `Status{code}` for a code
/// without one.
pub(super) fn status_name(c: u16) -> Name {
    Name::new(&reason(c).map_or_else(|| format!("Status{c}"), str::to_owned))
}

/// Returns the variant name of a `nXX` range: its class (`ClientError`).
pub(super) fn range_name(n: u16) -> Name {
    Name::new(&class(n).map_or_else(|| format!("Status{n}XX"), str::to_owned))
}
