//! The client methods that return a stream: items of a sequence media type and the bytes of a binary body.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use super::path::server_arg;
use crate::emit::rust::http::codec::{Generality, media_rank};
use crate::emit::rust::http::shared::{blob, op_path, status_check, status_pattern};
use crate::emit::rust::names::snake_with;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, holds, lit, snake_ident, ty};
use crate::ir::http::{Operation, Status};
use crate::ir::media::MediaKind;
use crate::ir::types::Ty;

/// (response index, item type and per sequential media type: content index, media, its kind, framing).
pub(crate) type StreamTarget<'a> = (usize, &'a Ty, Vec<(usize, &'a str, MediaKind, TokenStream)>);

/// Returns the success response that a method yields item by item. That is its index, the item
/// type and per sequential media type (content index, media, its kind, framing).
/// Every sequential media type must carry the same item type.
pub(crate) fn stream_target(op: &Operation) -> Option<StreamTarget<'_>> {
    let (ri, r) = op.responses.iter().enumerate().find(|(_, r)| r.is_success())?;
    let mut item: Option<&Ty> = None;
    let mut seq = vec![];
    for (ci, c) in r.contents.iter().enumerate() {
        let framing = match c.kind {
            MediaKind::JsonLines => {
                quote!(::honig::ItemStream::new(Some(status), body, ::honig::Framing::JsonLines))
            }
            MediaKind::JsonSeq => quote!(::honig::ItemStream::new(Some(status), body, ::honig::Framing::JsonSeq)),
            MediaKind::Sse => quote!(::honig::ItemStream::new(Some(status), body, ::honig::Framing::Sse).reconnecting(
                self.transport.clone(),
                again,
                declared
            )),
            // An `itemSchema` part list (3.2 "Streaming Multipart" and byte ranges). Its boundary is in `media`.
            MediaKind::MultipartMixed => {
                quote!(::honig::ItemStream::multipart(Some(status), body, &media))
            }
            MediaKind::Json
            | MediaKind::Linkset
            | MediaKind::Text
            | MediaKind::Bytes
            | MediaKind::Form
            | MediaKind::Multipart
            | MediaKind::Xml => continue,
        };
        let Ty::Vec(t) = &c.ty else { continue };
        if item.is_some_and(|i| i != t.as_ref()) {
            return None;
        }
        item = Some(t);
        seq.push((ci, c.media.as_str(), c.kind, framing));
    }
    Some((ri, item?, seq))
}

/// Returns the method that streams a success response of a sequential media type (`itemSchema`): `<op>` when the
/// response is a sequence in every media type, so the operation has no other method, else `<op>_stream`. Items are
/// decoded as they arrive and not as one `Vec`. `respond` decodes a whole response except
/// for the statuses that it is given.
pub(crate) fn stream_method(
    space: &Space<'_>,
    op: &Operation,
    arg: Option<&TokenStream>,
    prelude: &TokenStream,
    respond: &dyn Fn(&[Status]) -> TokenStream,
) -> Option<TokenStream> {
    let Some((ri, item, seq)) = stream_target(op) else { return blob_stream_method(op, arg, prelude, respond) };
    let multipart = seq.iter().any(|(_, _, kind, _)| *kind == MediaKind::MultipartMixed);
    let validated = holds(space, item).filter(|_| !multipart).map(|h| quote!(.validated::<#h>()));
    let limits = op.responses[ri].contents.iter().find(|c| c.kind.is_sequence()).map(|c| c.item_limits);
    let validated = match limits.and_then(crate::emit::rust::http::codec::item_limits) {
        Some(l) => Some(quote!(#validated.limited(#l))),
        None => validated,
    };
    let item = ty(space, item, true);
    // The response's `Content-Type` picks the framing; the first one otherwise.
    // Media types sharing a framing share a branch.
    let mut groups: Vec<(MediaKind, TokenStream, Vec<Literal>, Generality)> = vec![];
    for (_, media, key, f) in &seq {
        let key = *key;
        match groups.iter_mut().find(|(k, ..)| *k == key) {
            Some((_, _, ms, rank)) => {
                ms.push(lit(media));
                *rank = (*rank).min(media_rank(media));
            }
            None => groups.push((key, f.clone(), vec![lit(media)], media_rank(media))),
        }
    }
    let fallback = groups.first().map(|(_, f, ..)| f.clone())?;
    // Most specific media type first as in `decode_contents`. The first group
    // is also the fallback. It needs no check of its own when it comes last.
    let mut checked: Vec<_> = groups.iter().enumerate().collect();
    checked.sort_by_key(|(_, g)| g.3);
    if checked.last().is_some_and(|(i, _)| *i == 0) {
        checked.pop();
    }
    // One `else if` chain (clippy `collapsible_else_if`).
    let branches =
        checked.iter().map(|(_, (_, f, ms, _))| quote!(if #(::honig::__private::media_matches(&ct, #ms))||* { #f }));
    let framing = if checked.is_empty() { fallback } else { quote!(#(#branches)else* else { #fallback }) };
    let framing =
        quote!((#framing) #validated .max_pattern_time(self.max_pattern_time).max_item_bytes(self.max_body_bytes));
    let ct = (groups.len() > 1).then(|| quote!(let ct = ::honig::__private::Message::content_type(&resp).to_owned();));
    let media = multipart.then(|| quote!(let media = ::honig::__private::Message::content_type(&resp).to_owned();));
    let all_media = seq.iter().map(|(_, m, ..)| lit(m));
    // An event stream reconnects with the request that it sent. It is kept before the send.
    let m = op_path(op);
    let again = seq.iter().any(|(_, _, kind, _)| *kind == MediaKind::Sse).then(|| resend(&m));
    let status = op.responses[ri].status;
    let response = respond(&[status]);
    let server = server_arg(op, &m);
    let f = if only_sequence(op) { snake_ident(&op.name) } else { format_ident!("{}", snake_with(&op.name, "stream")) };
    // A success response is never `default`, so it has a check.
    let streams = status_check(status, &quote!(resp.status()))?;
    let doc = doc_opt(op.doc.as_deref());
    let deprecated = op.deprecated.then(|| quote!(#[deprecated]));
    // An event stream that reconnects keeps a clone of the transport.
    // The streamed status returned already: the rest of the body decodes every other.
    let other = other_statuses(&m);
    Some(quote! {
        #doc
        #deprecated
        pub async fn #f(
            &self,
            #server #arg
        ) -> Result<::honig::Streamed<::honig::ItemStream<#item>, #m::Response>, ::honig::ClientError> {
            #prelude
            // Decodes an answer that is not the stream whole, as the operation's response.
            let limit = self.max_pattern_time;
            let decode =
                move |resp: ::honig::Response| ::honig::__private::limited(limit, async move { #response });
            #again
            let resp = ::honig::__private::send_streaming(&self.transport, req).await?;
            let status = resp.status().as_u16();
            if #streams {
                ::honig::__private::check_response_media(
                    resp.status(),
                    ::honig::__private::Message::content_type(&resp),
                    None,
                    &[#(#all_media),*],
                )?;
                #ct
                #media
                let body = resp.into_body().into_stream();
                return Ok(::honig::Streamed::Stream(#framing));
            }
            #other
        }
    })
}

/// Returns whether the streamed success response of `op` is a sequence in every media type that it declares.
pub(crate) fn only_sequence(op: &Operation) -> bool {
    stream_target(op).is_some_and(|(ri, _, seq)| seq.len() == op.responses[ri].contents.len())
}

/// Returns what an event stream keeps to reconnect: the request to send again, and `declared`, which decodes an answer
/// that is not the stream as the operation's response. So a declared error stays typed.
fn resend(m: &TokenStream) -> TokenStream {
    quote! {
        let again = ::honig::__private::resendable(&req);
        let declared = move |resp| -> ::honig::BoxFuture<'static, Option<::honig::ClientError>> {
            Box::pin(async move {
                match decode(resp).await {
                    Ok(r) => #m::Response::into_result(r).err().map(Into::into),
                    Err(e) => Some(e),
                }
            })
        };
    }
}

/// Returns the answer of a streaming method to a status that it does not stream. The body is collected whole and
/// `decode` decodes it into the operation's `Response`. So a declared error arrives typed and an undeclared status is
/// still an error.
fn other_statuses(m: &TokenStream) -> TokenStream {
    quote! {
        let (head, body) = resp.into_parts();
        let body = body.collect_within(self.max_body_bytes).await?;
        let resp = ::honig::Response::from_parts(head, ::honig::Body::new(body));
        let other: Result<#m::Response, ::honig::ClientError> = decode(resp).await;
        Ok(::honig::Streamed::Whole(other?))
    }
}

/// Returns whether `op` has `<op>_stream` beside its own method.
pub(crate) fn streams_beside(op: &Operation) -> bool {
    if stream_target(op).is_some() { !only_sequence(op) } else { blob_statuses(op).is_some() }
}

/// Returns the success statuses of `op` whose body is binary. `None` when the first success response is not one: a JSON
/// `200` next to a binary `206` has no stream method.
fn blob_statuses(op: &Operation) -> Option<Vec<u16>> {
    let streamed: Vec<u16> = op
        .responses
        .iter()
        .filter(|r| r.is_success() && !r.contents.is_empty() && r.contents.iter().all(blob))
        .filter_map(|r| match r.status {
            Status::Code(c) => Some(c),
            Status::Range(_) | Status::Default => None,
        })
        .collect();
    let first = op.responses.iter().find(|r| r.is_success())?;
    matches!(first.status, Status::Code(c) if streamed.contains(&c)).then_some(streamed)
}

/// Returns `<op>_stream` for binary success responses: the operation's own `Response`, with the `Blob` of such a
/// status still arriving, for downloads too large to keep in memory. Every success status whose body is binary streams
/// (a `200` and a `206` for a range). Any other status is read whole and decoded as `<op>` decodes it.
pub(crate) fn blob_stream_method(
    op: &Operation,
    arg: Option<&TokenStream>,
    prelude: &TokenStream,
    respond: &dyn Fn(&[Status]) -> TokenStream,
) -> Option<TokenStream> {
    let streamed = blob_statuses(op)?;
    let server = server_arg(op, &op_path(op));
    let (m, f) = (op_path(op), format_ident!("{}", snake_with(&op.name, "stream")));
    let doc = doc_opt(op.doc.as_deref());
    let deprecated = op.deprecated.then(|| quote!(#[deprecated]));
    let codes = streamed.iter().map(|c| status_pattern(Status::Code(*c)));
    let response = respond(&[]);
    Some(quote! {
        #doc
        #deprecated
        pub async fn #f(&self, #server #arg) -> Result<#m::Response, ::honig::ClientError> {
            #prelude
            let resp = ::honig::__private::send_streaming(&self.transport, req).await?;
            let resp = if matches!(resp.status(), #(#codes)|*) {
                resp
            } else {
                let (head, body) = resp.into_parts();
                ::honig::Response::from_parts(head, ::honig::Body::new(body.collect_within(self.max_body_bytes).await?))
            };
            ::honig::__private::limited(self.max_pattern_time, async { #response }).await
        }
    })
}
