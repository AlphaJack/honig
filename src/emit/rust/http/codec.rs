//! Encoding and decoding bodies as the client and the server write them.

use honig::__private::media_matches;
use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use super::shared::{blob, enc, lists_part_types, send_media, style_variant, wrap};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::pascal_ident;
use crate::emit::rust::syntax::{has_float, holds, ident, lit, ty};
use crate::ir::http::{Content, ItemLimits};
use crate::ir::media::MediaKind;
use crate::ir::types::{Kind, Leaf, Ty};

/// Returns the `::honig::Framing` variant and the decode function of a sequential media kind.
fn sequence(kind: MediaKind) -> (&'static str, &'static str) {
    match kind {
        MediaKind::JsonSeq => ("JsonSeq", "json_seq_decode"),
        MediaKind::Sse => ("Sse", "sse_decode"),
        MediaKind::JsonLines
        | MediaKind::Json
        | MediaKind::Text
        | MediaKind::Bytes
        | MediaKind::Form
        | MediaKind::Multipart
        | MediaKind::MultipartMixed
        | MediaKind::Xml
        | MediaKind::Linkset => ("JsonLines", "jsonl_decode"),
    }
}

/// Returns `::honig::Framing` of a sequential media kind.
pub(crate) fn framing(kind: MediaKind) -> TokenStream {
    let variant = format_ident!("{}", sequence(kind).0);
    quote!(::honig::Framing::#variant)
}

/// Returns the `&[(part, media)]` that a multipart body encodes with. A request whose parts list several
/// types gets the choice of the caller from `p.part_types`. Only the client encodes requests with
/// `p` in scope. Everything else sends the first listed type of each part.
fn part_types(c: &Content) -> TokenStream {
    if !c.response && lists_part_types(c) {
        return chosen_types(c);
    }
    let types = encoding_types(c);
    quote!(&[#(#types),*])
}

/// Statements that put `e` (an owned place, moved or borrowed) into `target` as body `c`.
/// `parts`: a `parts` list of (property, header, value) is in scope for multipart bodies.
/// `by_ref`: `e` is already a reference, as when the client encodes a body from borrowed parameters. Only a kind
/// that the encoder borrows comes this way: a kind that moves into the request never does.
pub(crate) fn encode_body(
    space: &Space<'_>,
    target: &TokenStream,
    e: &TokenStream,
    c: &Content,
    parts: bool,
    by_ref: bool,
) -> TokenStream {
    let m = lit(&send_media(c));
    if let Some(bytes) = body_bytes(space, e, c, by_ref) {
        return quote!(::honig::__private::Message::set_body(&mut #target, #m, #bytes););
    }
    let arg = if by_ref { e.clone() } else { quote!(&#e) };
    match c.kind {
        // A range (`image/*`) goes out as the media type that the blob carries when it fits.
        MediaKind::Bytes if c.media.contains('*') => {
            let range = lit(&c.media);
            quote!(::honig::__private::set_blob_in(&mut #target, #range, #e);)
        }
        MediaKind::Bytes => quote!(::honig::__private::set_blob(&mut #target, #m, #e);),
        MediaKind::Multipart if !c.transfer.is_empty() => {
            let types = part_types(c);
            // `contentEncoding: base64` fields. Each part is base64 with its `Content-Transfer-Encoding`.
            let names = c.transfer.iter().map(|p| lit(p));
            let transfer = quote!([#((#names, "Content-Transfer-Encoding", "base64".to_owned())),*]);
            let headers = if parts { quote!(&[&parts[..], &#transfer[..]].concat()) } else { quote!(&#transfer) };
            quote! {
                let (ct, bytes) = ::honig::__private::multipart_encode_with(#arg, #types, #headers)?;
                ::honig::__private::Message::set_body(&mut #target, ct, bytes);
            }
        }
        MediaKind::Multipart => {
            let types = part_types(c);
            if parts {
                quote! {
                    let (ct, bytes) = ::honig::__private::multipart_encode_with(#arg, #types, &parts)?;
                    ::honig::__private::Message::set_body(&mut #target, ct, bytes);
                }
            } else {
                quote! {
                    let (ct, bytes) = ::honig::__private::multipart_encode(#arg, #types)?;
                    ::honig::__private::Message::set_body(&mut #target, ct, bytes);
                }
            }
        }
        MediaKind::MultipartMixed => {
            let types = part_types(c);
            quote! {
                let (ct, bytes) = ::honig::__private::mixed_encode(#arg, #m, #types)?;
                ::honig::__private::Message::set_body(&mut #target, ct, bytes);
            }
        }
        // What is left is a sequential body sent as it is produced. `body_bytes` handled every other kind.
        MediaKind::Json
        | MediaKind::Linkset
        | MediaKind::Text
        | MediaKind::Xml
        | MediaKind::Form
        | MediaKind::JsonLines
        | MediaKind::JsonSeq
        | MediaKind::Sse => {
            let framing = framing(c.kind);
            quote!(::honig::__private::set_items(&mut #target, #m, #e, #framing)?;)
        }
    }
}

/// Returns the bytes of body `c` from `e` when it is encoded whole (`set_body` accepts them). `None` for a blob, a
/// multipart body or one sent as it is produced. `by_ref` as for [`encode_body`].
pub(crate) fn body_bytes(space: &Space<'_>, e: &TokenStream, c: &Content, by_ref: bool) -> Option<TokenStream> {
    let arg = if by_ref { e.clone() } else { quote!(&#e) };
    Some(match c.kind {
        MediaKind::Json if has_float(space, &c.ty) => quote!(::honig::__private::json_encode(#arg)?),
        MediaKind::Json => quote!(::honig::__private::json_encode_unchecked(#arg)?),
        MediaKind::Linkset => quote!(::honig::__private::linkset_encode(#arg)?.into_bytes()),
        // An owned `String` body moves into the response (no copy). A named string type converts first. The
        // function form also accepts `*body` (the body of a boxed variant). `*body.into_bytes()` would misparse that.
        MediaKind::Text if matches!(c.ty, Ty::Leaf(Leaf::String)) => quote!(String::into_bytes(#e)),
        MediaKind::Text => quote!(::honig::__private::text_encode_as(#e)?),
        MediaKind::Xml => match xml_root(space, c) {
            Some(root) => quote!(::honig::__private::xml_encode_root(#arg, #root)?),
            None => quote!(::honig::__private::xml_encode(#arg)?),
        },
        MediaKind::Form if !form_types(c).is_empty() => {
            let styles = form_encode_styles(c);
            let types = form_types(c);
            quote!(::honig::__private::form_encode_with(#arg, &[#(#styles),*], &[#(#types),*])?)
        }
        MediaKind::Form if !c.form_styles.is_empty() => {
            let styles = form_encode_styles(c);
            quote!(::honig::__private::form_encode_styled(#arg, &[#(#styles),*])?)
        }
        MediaKind::Form => quote!(::honig::__private::form_encode(#arg)?),
        MediaKind::Bytes
        | MediaKind::Multipart
        | MediaKind::MultipartMixed
        | MediaKind::JsonLines
        | MediaKind::JsonSeq
        | MediaKind::Sse => return None,
    })
}

/// Returns the struct of each item of the XML root list of `c`, which its root refers to through `super::types`.
pub(crate) fn xml_child<'a>(space: &'a Space<'_>, c: &'a Content) -> Option<&'a Ty> {
    c.xml.as_ref()?.item.as_ref()?;
    if let Ty::Vec(t) | Ty::Array(t, _) = space.types.unalias(&c.ty)
        && let Ty::Named(id) = space.types.unalias(t)
        && matches!(space.types.get(*id).kind, Kind::Struct(_))
    {
        return Some(t);
    }
    None
}

/// Returns the shape of the root element of an XML body that is a list or a value. Its one field, `value`, holds the
/// items or the text.
pub(crate) fn xml_root(space: &Space<'_>, c: &Content) -> Option<TokenStream> {
    let root = c.xml.as_ref()?;
    let name = lit(&root.name);
    let namespace = lit(root.namespace.as_deref().unwrap_or(""));
    let prefix = lit(root.prefix.as_deref().unwrap_or(""));
    let mut uses = None;
    let field = if let Some(item) = &root.item {
        let item = lit(item);
        let child = if let Some(t) = xml_child(space, c) {
            let t = ty(space, t, true);
            uses = Some(quote!(
                use super::types;
            ));
            Some(quote!(child: Some(<#t as ::honig::__private::XmlShape>::xml),))
        } else {
            None
        };
        quote!(placement: ::honig::__private::Placement::List, name: #item, item: #item, #child)
    } else {
        quote!(placement: ::honig::__private::Placement::Text,)
    };
    Some(quote!({
        #uses
        static ROOT: ::honig::__private::XmlNode = ::honig::__private::XmlNode {
            name: #name,
            namespace: #namespace,
            prefix: #prefix,
            fields: &[::honig::__private::XmlField { #field required: true, ..::honig::__private::XmlField::new("value") }],
        };
        &ROOT
    }))
}

/// Emits the encoding of the contents. `variants` is the path of the enum of several contents and which of its variants
/// are boxed. With `borrowed`, `e` is a reference to the body (the client encodes borrowed parameters). So is the value
/// of each variant.
pub(crate) fn encode_contents(
    space: &Space<'_>,
    target: &TokenStream,
    e: &TokenStream,
    contents: &[Content],
    (enum_path, plan): (&TokenStream, &[bool]),
    parts: bool,
    borrowed: bool,
) -> TokenStream {
    if let [c] = contents {
        return encode_body(space, target, e, c, parts, borrowed);
    }
    let arms = contents.iter().zip(plan).map(|(c, b)| {
        let v = pascal_ident(&c.variant);
        let inner = match (*b, borrowed) {
            (true, true) => quote!(&**b),
            (true, false) => quote!(*b),
            (false, _) => quote!(b),
        };
        let stmts = encode_body(space, target, &inner, c, parts, borrowed);
        quote!(#enum_path::#v(b) => { #stmts })
    });
    quote!(match #e { #(#arms)* })
}

/// How a body is decoded: where it is and how errors propagate.
pub(crate) struct Decode {
    /// The variable with the status of a response. `None` for a request.
    pub(crate) status: Option<TokenStream>,
    pub(crate) ct: TokenStream,
    pub(crate) body: TokenStream,
    /// Error propagation (`?` or `.map_err(...)?`).
    pub(crate) q: TokenStream,
    /// What the body is. It decides how a binary body becomes its own `Vec<u8>`.
    pub(crate) held: Held,
    /// The body still to come (`stream`) of a request, or of a response whose operation has a binary body. A binary
    /// body consumes it as it arrives.
    pub(crate) stream: Option<TokenStream>,
}

impl Decode {
    /// Returns who decodes, as a decoder of the runtime expects it: a response's status or the request.
    fn status_expr(&self) -> TokenStream {
        self.status.as_ref().map_or_else(|| quote!(::honig::__private::Incoming), |s| quote!(Some(#s)))
    }
}

/// The body a decoder decodes.
#[derive(Clone, Copy)]
pub(crate) enum Held {
    /// A response's bytes nothing uses afterwards: moved out without a copy.
    Moved,
    /// Bytes that something uses afterwards: copied. That is a response kept for its headers or a borrowed request.
    Borrowed,
    /// A request's body the decoder owns: moved, not copied.
    Taken,
}

/// Returns the `(name, style, shape, explode)` of each styled form field as the decoder expects them.
fn form_decode_styles(c: &Content) -> Vec<TokenStream> {
    c.form_styles
        .iter()
        .map(|(p, st, ex, _, shape)| {
            let shape = ident(shape);
            let (p, st) = (lit(p), style_variant(*st));
            quote!((#p, #st, ::honig::__private::Shape::#shape, ::honig::__private::Explode(#ex)))
        })
        .collect()
}

/// Returns the `types` argument of `runtime::form_encode_with` and `runtime::form_decode_with`.
fn form_types(c: &Content) -> Vec<TokenStream> {
    c.encoding
        .iter()
        .filter(|(_, ct)| matches!(MediaKind::of(ct.split(',').next().unwrap_or("")), MediaKind::Json | MediaKind::Xml))
        .map(|(p, ct)| type_pair(p, ct))
        .collect()
}

/// Returns the `(name, style)` of each styled form field as the encoder expects them.
fn form_encode_styles(c: &Content) -> Vec<TokenStream> {
    c.form_styles
        .iter()
        .map(|(p, st, ex, ar, _)| {
            let (p, e) = (lit(p), enc(*st, *ex, *ar));
            quote!((#p, #e))
        })
        .collect()
}

/// Returns `.map(...)` that unwraps a decoded `::honig::__private::formats::Validated` of `t`: the decoder decodes `t` with the
/// text of its library formats checked first. `None` when `t` contains none.
pub(crate) fn validated_map(space: &Space<'_>, t: &Ty) -> Option<TokenStream> {
    let h = holds(space, t)?;
    let t = ty(space, t, true);
    Some(quote!(.map(::honig::__private::formats::Validated::<#t, #h>::into_inner)))
}

/// Returns the expression that decodes one content and whether it is a `Result`.
pub(crate) fn decode_body(space: &Space<'_>, c: &Content, d: &Decode) -> (TokenStream, bool) {
    let (status, ct, body) = (&d.status_expr(), &d.ct, &d.body);
    // A multipart decoder keeps slices of the body for its parts. A clone of `Bytes` shares the buffer.
    let owned = if matches!(d.held, Held::Borrowed) { quote!(#body.clone()) } else { quote!(#body) };
    match c.kind {
        MediaKind::Json => {
            let checked = validated_map(space, &c.ty);
            (quote!(::honig::__private::json_decode(#status, &#body) #checked), true)
        }
        MediaKind::Linkset => {
            (quote!(::honig::__private::linkset_decode(#status, ::honig::__private::utf8_text(#status, &#body)?)), true)
        }
        MediaKind::Text if matches!(c.ty, Ty::Leaf(Leaf::String)) => {
            (quote!(::honig::__private::text_decode(#status, &#body)), true)
        }
        MediaKind::Text => (quote!(::honig::__private::text_decode_as(#status, &#body)), true),
        MediaKind::Xml => match xml_root(space, c) {
            Some(root) => (quote!(::honig::__private::xml_decode_root(#status, &#body, #root)), true),
            None => (quote!(::honig::__private::xml_decode(#status, &#body)), true),
        },
        MediaKind::Bytes => {
            let bytes = match d.held {
                Held::Moved | Held::Taken => quote!(Vec::from(#body)),
                Held::Borrowed => quote!(#body.to_vec()),
            };
            let typed = match (&d.stream, d.held) {
                (Some(stream), Held::Taken) => quote!(::honig::Blob::from_request(#body, &#stream)),
                (Some(stream), Held::Moved) => quote!(::honig::Blob::from_response(#body, #stream)),
                (Some(stream), Held::Borrowed) => quote!(::honig::Blob::from_response(#body.clone(), #stream)),
                // The collected `Bytes` become the blob as they are.
                (_, Held::Moved) => quote!(::honig::Blob::from(#body)),
                _ => quote!(::honig::Blob::from(#bytes)),
            };
            // A range (`image/*`) says less than the `Content-Type` that came: the blob keeps that.
            let typed = if c.media.contains('*') { quote!(#typed.with_content_type(#ct)) } else { typed };
            (if blob(c) { typed } else { bytes }, false)
        }
        MediaKind::Form if !form_types(c).is_empty() => {
            let styles = form_decode_styles(c);
            let types = form_types(c);
            (quote!(::honig::__private::form_decode_with(#status, &#body, &[#(#styles),*], &[#(#types),*])), true)
        }
        MediaKind::Form if !c.form_styles.is_empty() => {
            let styles = form_decode_styles(c);
            (quote!(::honig::__private::form_decode_styled(#status, &#body, &[#(#styles),*])), true)
        }
        MediaKind::Form => (quote!(::honig::__private::form_decode(#status, &#body)), true),
        MediaKind::Multipart => (quote!(::honig::__private::multipart_decode(#status, #ct, #owned)), true),
        MediaKind::MultipartMixed => {
            let prefix = c.positional_prefix.map_or_else(
                || quote!(None),
                |n| {
                    let n = Literal::usize_unsuffixed(n);
                    quote!(Some(#n))
                },
            );
            (quote!(::honig::__private::mixed_decode(#status, #ct, #owned, #prefix)), true)
        }
        MediaKind::JsonLines | MediaKind::JsonSeq | MediaKind::Sse => decode_sequence(space, c, d),
    }
}

/// Returns the expression that decodes a sequential body (JSON Lines, JSON text sequences, SSE) and whether it is a
/// `Result`. Each item has the text of its library formats checked first, and the sequence its `minItems`, `maxItems`
/// and `uniqueItems`.
fn decode_sequence(space: &Space<'_>, c: &Content, d: &Decode) -> (TokenStream, bool) {
    let (status, body) = (&d.status_expr(), &d.body);
    // A sequential request body the adapter left unread reaches the handler as it arrives.
    if let (true, Some(stream), Held::Taken) = (c.streams(), &d.stream, d.held) {
        let framing = framing(c.kind);
        // Each item has the text of its library formats checked first.
        let checked = if let Ty::Vec(item) = &c.ty { holds(space, item) } else { None };
        let received = match checked {
            Some(h) => quote!(::honig::Items::from_request_validated::<#h>(&#body, &#stream, #framing)),
            None => quote!(::honig::Items::from_request(&#body, &#stream, #framing)),
        };
        // `minItems`, `maxItems` and `uniqueItems` apply to the items as they arrive.
        return match item_limits(c.item_limits) {
            Some(l) => (quote!(#received.and_then(|items| items.limited(#l))), true),
            None => (received, true),
        };
    }
    let f = format_ident!("{}", sequence(c.kind).1);
    let items = c.streams().then(|| quote!(.map(::honig::Items::from)));
    // Each item has the text of its library formats checked first.
    let item = if let Ty::Vec(item) = &c.ty { Some(item.as_ref()) } else { None };
    let checked = item.and_then(|item| {
        holds(space, item).map(|h| {
            let item = ty(space, item, true);
            quote!(.map(|v: Vec<::honig::__private::formats::Validated<#item, #h>>| {
                v.into_iter().map(::honig::__private::formats::Validated::into_inner).collect::<Vec<_>>()
            }))
        })
    });
    let limited =
        item_limits(c.item_limits).map(|l| quote!(.and_then(|v| ::honig::__private::limit_items(#status, v, #l))));
    (quote!(::honig::__private::#f(#status, &#body) #checked #limited #items), true)
}

/// Returns `::honig::__private::Limits` of a sequence's `minItems`, `maxItems` and `uniqueItems`. `None` without any.
pub(crate) fn item_limits(l: ItemLimits) -> Option<TokenStream> {
    if l.is_empty() {
        return None;
    }
    let count = |n: Option<u64>| match n {
        Some(n) => {
            let n = Literal::u64_unsuffixed(n);
            quote!(Some(#n))
        }
        None => quote!(None),
    };
    let (min, max, unique) = (count(l.min), count(l.max), l.unique);
    Some(quote!(::honig::__private::Limits { min: #min, max: #max, unique: #unique }))
}

/// How general a `content` key is with the most specific first. "Only the most specific key is applicable" (3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Generality {
    /// `text/plain; charset=utf-8`.
    WithParameters,
    /// `text/plain`.
    Exact,
    /// `text/*`.
    Range,
    /// `*/*`.
    Any,
}

/// Returns how general a `content` key is.
pub(crate) fn media_rank(media: &str) -> Generality {
    let (essence, params) = media.split_once(';').map_or((media, ""), |(e, p)| (e, p));
    match essence.trim() {
        "*/*" => Generality::Any,
        e if e.ends_with("/*") => Generality::Range,
        _ if params.trim().is_empty() => Generality::Exact,
        _ => Generality::WithParameters,
    }
}

/// Returns the expression that decodes `contents` and chooses by content type.
///
/// `enum_path` is the path of the enum of one variant per media type; `None` when every one decodes into the same type.
pub(crate) fn decode_contents(
    space: &Space<'_>,
    contents: &[Content],
    plan: &[bool],
    enum_path: Option<&TokenStream>,
    d: &Decode,
) -> TokenStream {
    let one = |c: &Content| {
        let (e, fallible) = decode_body(space, c, d);
        let q = &d.q;
        if fallible { quote!(#e #q) } else { e }
    };
    if let [c] = contents {
        return one(c);
    }
    let ct = &d.ct;
    let variant = |c: &Content, x: TokenStream| {
        let v = pascal_ident(&c.variant);
        enum_path.map_or_else(|| x.clone(), |p| quote!(#p::#v(#x)))
    };
    let fallback = variant(&contents[0], wrap(plan[0], one(&contents[0])));
    let mut chain = quote!({ #fallback });
    // "For requests that match multiple keys, only the most specific key is
    // applicable" (3.2 `content`). `text/plain` is tried before `text/*`
    // whatever the document order. The chain is built inside out.
    let mut order: Vec<(&Content, &bool)> = contents.iter().zip(plan).collect();
    order.sort_by_key(|(c, _)| media_rank(&c.media));
    // Media types that decode the same way share one condition. One that decodes as the fallback needs none, unless a
    // media type checked after it may match it too (`application/*` after `application/xml`).
    let fallback = fallback.to_string();
    let mut groups: Vec<(Vec<Literal>, TokenStream)> = vec![];
    let mut checked: Vec<&str> = vec![];
    for (c, b) in order.into_iter().rev() {
        let (m, x) = (lit(&c.media), variant(c, wrap(*b, one(c))));
        let overlaps = checked.iter().any(|a| media_matches(&c.media, a) || media_matches(a, &c.media));
        if x.to_string() == fallback && !overlaps {
            continue;
        }
        checked.push(&c.media);
        match groups.last_mut() {
            Some((ms, last)) if last.to_string() == x.to_string() => ms.push(m),
            _ => groups.push((vec![m], x)),
        }
    }
    for (ms, x) in groups {
        chain = quote!(if #(::honig::__private::media_matches(#ct, #ms))||* { #x } else #chain);
    }
    chain
}

/// Returns the `encoding.contentType` of each property. The first listed when there are several.
pub(crate) fn encoding_types(c: &Content) -> impl Iterator<Item = TokenStream> + '_ {
    c.encoding.iter().map(|(p, ct)| type_pair(p, ct))
}

/// Returns `(property, media type)` with the first of a comma-separated list.
pub(crate) fn type_pair(p: &str, ct: &str) -> TokenStream {
    let (p, ct) = (lit(p), lit(ct.split(',').next().unwrap_or(ct).trim()));
    quote!((#p, #ct))
}

/// Returns the part types a request sends: `p.part_types` chosen among each part's declared list.
pub(crate) fn chosen_types(c: &Content) -> TokenStream {
    let declared = c.encoding.iter().map(|(p, ct)| {
        let (p, ct) = (lit(p), lit(ct));
        quote!((#p, #ct))
    });
    quote!(&p.part_types.choose(&[#(#declared),*])?)
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::{Generality, ItemLimits, MediaKind, framing, item_limits, media_rank, type_pair};

    /// The rank of a `content` key, most specific first: parameters, exact type, range, any.
    #[test]
    fn a_media_type_ranks_by_how_much_it_names() {
        assert_eq!(media_rank("text/plain; charset=utf-8"), Generality::WithParameters);
        assert_eq!(media_rank("application/json"), Generality::Exact);
        assert_eq!(media_rank("application/json; "), Generality::Exact);
        assert_eq!(media_rank("text/*"), Generality::Range);
        assert_eq!(media_rank("*/*"), Generality::Any);
    }

    /// A sequence with no keyword checks nothing. Each keyword it has goes into the limits as written.
    #[test]
    fn item_limits_carry_each_keyword() {
        assert!(item_limits(ItemLimits::default()).is_none());
        assert!(item_limits(ItemLimits { unique: true, ..ItemLimits::default() }).is_some());
        let limits = item_limits(ItemLimits { min: Some(1), max: None, unique: true }).map(|t| t.to_string());
        let want = quote!(::honig::__private::Limits { min: Some(1), max: None, unique: true }).to_string();
        assert_eq!(limits, Some(want));
    }

    /// A part listed with several media types encodes with the first.
    #[test]
    fn a_part_type_is_the_first_listed() {
        let pair = type_pair("image", "image/png, image/jpeg").to_string();
        assert_eq!(pair, quote!(("image", "image/png")).to_string());
    }

    /// Each sequential kind has its own framing. Any other kind is JSON lines.
    #[test]
    fn each_sequential_kind_has_its_framing() {
        assert_eq!(framing(MediaKind::JsonSeq).to_string(), quote!(::honig::Framing::JsonSeq).to_string());
        assert_eq!(framing(MediaKind::Sse).to_string(), quote!(::honig::Framing::Sse).to_string());
        assert_eq!(framing(MediaKind::JsonLines).to_string(), quote!(::honig::Framing::JsonLines).to_string());
    }
}
