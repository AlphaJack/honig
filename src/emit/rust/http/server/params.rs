//! Reading an operation's parameters from a request.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::emit::rust::http::codec::{Decode, Held};
use crate::emit::rust::http::codec::{decode_contents, media_rank};
use crate::emit::rust::http::paths::template;
use crate::emit::rust::http::shared::Boxing;
use crate::emit::rust::http::shared::{explode_of, num, query_media, shape, style};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::snake_ident;
use crate::emit::rust::syntax::{json_tokens, lit};
use crate::ir::http::{Content, Location, Operation, Param};
use crate::ir::media::MediaKind;
use crate::ir::types::{JsonKind, Leaf, Ty};

#[expect(
    clippy::struct_excessive_bools,
    reason = "each says whether the handler reads one input of the request: any set of them occurs"
)]
pub(crate) struct ParamInputs {
    pub(crate) req: bool,
    pub(crate) captures: bool,
    pub(crate) raw_query: bool,
    pub(crate) query: bool,
    pub(crate) body: bool,
    /// A binary or sequential body: moved out of the request into the parameters.
    pub(crate) take: bool,
}

/// Does the operation accept a binary body (`application/octet-stream`, ...) or a sequential one (`application/jsonl`,
/// ...)? It moves into the parameters and is not copied. It reaches the handler as it arrives.
pub(crate) fn takes_body(op: &Operation) -> bool {
    op.body.as_ref().is_some_and(|b| b.contents.iter().any(taken))
}

fn taken(c: &Content) -> bool {
    c.kind == MediaKind::Bytes || c.streams()
}

/// Returns the media types of the body with whether each moves into the parameters, in the order the decoder tries
/// them: most specific first, then the first declared for any other `Content-Type`. `None` when none moves.
pub(crate) fn taken_media(op: &Operation) -> Option<Vec<(&str, bool)>> {
    let contents = &op.body.as_ref()?.contents;
    let first = contents.first()?;
    if contents.iter().all(taken) {
        return Some(vec![("*/*", true)]);
    }
    if !contents.iter().any(taken) {
        return None;
    }
    let mut ranked: Vec<&Content> = contents.iter().collect();
    ranked.sort_by_key(|c| media_rank(&c.media));
    Some(ranked.into_iter().map(|c| (c.media.as_str(), taken(c))).chain([("*/*", taken(first))]).collect())
}

/// Whether `op` has nothing to decode from the request: no parameter, no body and one media type to answer in.
pub(crate) fn takes_nothing(op: &Operation) -> bool {
    op.params.is_empty() && op.body.is_none() && !crate::emit::rust::http::shared::chooses_media(op)
}

pub(crate) fn param_inputs(op: &Operation) -> ParamInputs {
    let has = |l: Location| op.params.iter().any(|p| p.location == l);
    ParamInputs {
        // A body needs the request for its content type. It is checked against the declared media types. It is buffered
        // to pick one of several (multipart) or to tell an absent body.
        req: has(Location::Header) || has(Location::Cookie) || has(Location::Part) || op.body.is_some(),
        captures: has(Location::Path),
        raw_query: has(Location::QueryString),
        query: has(Location::Query),
        body: op.body.is_some() || has(Location::Part),
        take: takes_body(op),
    }
}

/// Returns an exploded form object spreads its properties over the whole query
/// (`?R=100&G=200`): `raw` without the operation's other query parameters.
pub(crate) fn spread_object(space: &Space<'_>, op: &Operation, p: &Param, raw: TokenStream) -> TokenStream {
    let spread = p.location == Location::Query
        && p.content.is_none()
        && matches!(p.style, crate::ir::http::Style::Form)
        && p.explode
        && matches!(space.kind_of(p.ty.non_null()), JsonKind::Object);
    if !spread {
        return raw;
    }
    let others = op.params.iter().filter(|o| o.location == Location::Query && o.wire != p.wire).map(|o| lit(&o.wire));
    quote!(::honig::__private::without_keys(#raw, &[#(#others),*]))
}

/// Returns where parameter `p` is in the request as a JSON pointer: `/query/limit`. Validation points to it the same
/// way.
pub(crate) fn param_pointer(p: &Param) -> String {
    let loc = match p.location {
        Location::Path => "path",
        Location::Query | Location::QueryString => "query",
        Location::Header => "header",
        Location::Cookie => "cookie",
        // `/body/<property>/<header>`: the part the header travels in.
        Location::Part => "body",
    };
    let key = crate::json::escape_token;
    match p.part.as_deref() {
        Some(part) => format!("/{loc}/{}/{}", key(part), key(&p.wire)),
        None => format!("/{loc}/{}", key(&p.wire)),
    }
}

/// Returns where the server gets one parameter from as an `Option<Value>` expression. `at` is its
/// [`param_pointer`].
#[expect(clippy::too_many_arguments, reason = "the parts of one parameter that its source needs")]
pub(crate) fn param_source(
    p: &Param,
    vars: &[String],
    s: &TokenStream,
    shape: &TokenStream,
    explode: &TokenStream,
    wire: &Literal,
    at: &Literal,
    body: &TokenStream,
) -> TokenStream {
    match p.location {
        Location::Path => {
            let cap = match cap_index(vars, p) {
                0 => quote!(captures.first()),
                i => {
                    let i = num(i);
                    quote!(captures.get(#i))
                }
            };
            quote!(#cap.map(|c| ::honig::__private::decode_path(c, #at, #s, #shape, #explode)).transpose()?)
        }
        // `allowEmptyValue`: a bare `?flag` turns a boolean on; other
        // non-string types decode an empty value as absent.
        Location::Query if p.allow_empty => {
            let inner = p.ty.non_null();
            let empty = if *inner == Ty::Leaf(Leaf::Bool) {
                quote!(True)
            } else if *inner == Ty::Leaf(Leaf::String) {
                quote!(Kept)
            } else {
                quote!(Absent)
            };
            quote!(::honig::__private::empty_value(::honig::__private::decode_query(query, #wire, #at, #s, #shape, #explode)?, ::honig::__private::EmptyValue::#empty))
        }
        Location::Query => quote!(::honig::__private::decode_query(query, #wire, #at, #s, #shape, #explode)?),
        Location::QueryString => {
            let media = query_media(p);
            quote!(::honig::__private::decode_querystring(raw_query, #at, #media)?)
        }
        Location::Header => {
            quote!(::honig::__private::decode_header(::honig::__private::joined_header(req.headers(), #wire).as_deref(), #at, #s, #shape, #explode)?)
        }
        Location::Cookie => {
            quote!(::honig::__private::decode_cookie(::honig::__private::Message::header(req, "cookie").as_deref(), #wire, #at, #s, #shape, #explode)?)
        }
        Location::Part => {
            let part = lit(p.part.as_deref().unwrap_or_default());
            quote!(::honig::__private::decode_header(::honig::__private::part_header(::honig::__private::Message::content_type(req), &#body, #part, #wire).as_deref(), #at, #s, #shape, #explode)?)
        }
    }
}

/// Returns the position of path parameter `p` among the template's variables.
fn cap_index(vars: &[String], p: &Param) -> usize {
    vars.iter().position(|v| v == &p.wire).unwrap_or(0)
}

/// Returns how the server decodes a plain parameter from its text with no `Value` in between. That is an integer,
/// number, boolean or string, or an array in the query, without `content`, `default` or `allowEmptyValue`. It is a
/// `Result` expression. `None` for every other parameter. Those go through `::honig::__private::from_param`.
pub(crate) fn text_decode(
    space: &Space<'_>,
    p: &Param,
    vars: &[String],
    s: &TokenStream,
    wire: &Literal,
    at: &Literal,
) -> Option<TokenStream> {
    let kind = space.kind_of(p.ty.non_null());
    let scalar = matches!(kind, JsonKind::Integer | JsonKind::Number | JsonKind::Bool | JsonKind::String);
    let list = kind == JsonKind::Array && p.location == Location::Query && !p.allow_empty;
    if !(scalar || list) || p.content.is_some() || p.default.is_some() || p.style == crate::ir::http::Style::DeepObject
    {
        return None;
    }
    if list {
        let explode = explode_of(p.explode);
        let items = quote!(::honig::__private::query_list(query, #wire, #at, #s, #explode));
        return Some(quote!(#items.and_then(|items| ::honig::__private::from_list(items, #at))));
    }
    let text = match p.location {
        Location::Path => {
            let i = num(cap_index(vars, p));
            return Some(quote!(::honig::__private::path_param(captures, #i, #s, #at)));
        }
        Location::Query if p.allow_empty => return None,
        Location::Query => quote!(::honig::__private::query_text(query, #wire, #at)),
        Location::Header => {
            let text =
                quote!(::honig::__private::joined_header(req.headers(), #wire).map(::honig::__private::trimmed_header));
            return Some(quote!(::honig::__private::from_text(#text, #at)));
        }
        Location::Cookie => {
            quote!(::honig::__private::cookie_text(::honig::__private::Message::header(req, "cookie").as_deref(), #wire, #at, #s))
        }
        Location::QueryString | Location::Part => return None,
    };
    // A `?` of its own would hide which of the two calls failed.
    Some(quote!(#text.and_then(|text| ::honig::__private::from_text(text, #at))))
}

/// Decodes every parameter and the body into `Params`.
pub(crate) fn server_params(
    space: &Space<'_>,
    op: &Operation,
    m: &TokenStream,
    inputs: &ParamInputs,
    bx: &Boxing,
) -> TokenStream {
    let f = format_ident!("decode_request");
    let read = [
        (inputs.req, quote!(request: req)),
        (inputs.captures, quote!(captures)),
        (inputs.raw_query, quote!(raw_query)),
        (inputs.query, quote!(query)),
        (inputs.body, quote!(body)),
        (inputs.take, quote!(stream)),
        (crate::emit::rust::http::shared::chooses_media(op), quote!(media)),
    ]
    .into_iter()
    .filter_map(|(used, field)| used.then_some(field))
    .collect::<Vec<_>>();
    // The body. It is moved out of the request for a binary body. Otherwise it is borrowed from it.
    let body_expr = quote!(body);
    let vars: Vec<String> = template(&op.path).into_iter().filter_map(Result::err).collect();
    let fields = op.params.iter().map(|p| {
        let (wire, at) = (lit(&p.wire), lit(&param_pointer(p)));
        // A parameter with `content` is one encoded string on the wire.
        let shape =
            if p.content.is_some() { quote!(::honig::__private::Shape::Primitive) } else { shape(space, &p.ty) };
        let (s, explode) = (style(p), explode_of(p.explode));
        // Scalars decode from their text: no `Value` in between.
        let checked = crate::emit::rust::http::codec::validated_map(space, &p.ty);
        if let Some(decode) = text_decode(space, p, &vars, &s, &wire, &at) {
            let n = snake_ident(&p.name);
            return quote!(#n: #decode #checked?,);
        }
        let raw = spread_object(space, op, p, param_source(p, &vars, &s, &shape, &explode, &wire, &at, &body_expr));
        // A query string of any structured media type travels as JSON (`query_media`).
        let json = p.content == Some(MediaKind::Json)
            || p.location == Location::QueryString
                && !matches!(p.content, Some(MediaKind::Form | MediaKind::Text | MediaKind::Bytes));
        let from =
            if json { quote!(::honig::__private::from_json_param) } else { quote!(::honig::__private::from_param) };
        let n = snake_ident(&p.name);
        // An absent parameter with a `default` decodes as that default. One that allocates is built only then.
        let raw = match &p.default {
            Some(default) if default.is_null() || default.is_boolean() => {
                let json = json_tokens(default);
                quote!(#raw.or(Some(#json)))
            }
            Some(default) => {
                let json = json_tokens(default);
                quote!(#raw.or_else(|| Some(#json)))
            }
            None => raw,
        };
        quote!(#n: #from(#raw, #at) #checked?,)
    });
    let body = op.body.as_ref().map(|b| {
        let d = Decode {
            status: None,
            ct: quote!(::honig::__private::Message::content_type(req)),
            body: body_expr.clone(),
            q: quote!(?),
            held: if inputs.take { Held::Taken } else { Held::Moved },
            stream: Some(quote!(stream)),
        };
        let e = decode_contents(space, &b.contents, &bx.body_enum, Some(&quote!(#m::Body)), &d);
        if b.required {
            quote!(body: #e,)
        } else {
            // Present when sent: an empty form body is still a body, and so is one still to come without a media type.
            let unsent = inputs.take.then(|| quote!(&& !stream.is_present()));
            quote!(body: if #body_expr.is_empty() #unsent && ::honig::__private::Message::header(req, "content-type").is_none() { None } else { Some(#e) },)
        }
    });
    // `415` before decoding: JSON sent as `text/plain` is not JSON the description accepts.
    let media_check = op.body.as_ref().map(|b| {
        let media = b.contents.iter().map(|c| lit(&c.media));
        quote!(::honig::__private::check_media(::honig::__private::Message::content_type(req), &[#(#media),*])?;)
    });
    // Which listed type each part went out as is the client's choice; the parts carry their own `Content-Type`.
    let part_types = crate::emit::rust::http::shared::part_types_init(op);
    // The media type that `Accept` chose by its index in the `produces` of the operation. Same list and same order.
    let media = crate::emit::rust::http::shared::chooses_media(op)
        .then(|| quote!(media_type: #m::MediaType::from_index(media),));
    let value = quote!(Self { #(#fields)* #body #part_types #media });
    decoder(&f, m, &read, media_check.as_ref(), &value)
}

/// Returns the decoder `f`. It binds what it uses of the `DecoderInput`, checks the media type of the body and builds
/// `value`.
fn decoder(
    f: &proc_macro2::Ident,
    m: &TokenStream,
    read: &[TokenStream],
    media_check: Option<&TokenStream>,
    value: &TokenStream,
) -> TokenStream {
    let bind = quote!(let ::honig::__private::DecoderInput { #(#read,)* .. } = incoming;);
    quote! {
        impl ::honig::__private::DecodeRequest for #m::Params {
            fn #f(incoming: ::honig::__private::DecoderInput<'_>) -> Result<Self, ::honig::Rejection> {
                #bind
                #media_check
                Ok(#value)
            }
        }
    }
}
