//! Rust syntax helpers shared by the emitters.

use proc_macro2::{Ident, Literal, Span, TokenStream};
use quote::{ToTokens, format_ident, quote};

use crate::emit::rust::names::{pascal, pascal_with, snake};
use crate::emit::rust::space::{Space, WORD};
use crate::ir::names::Name;
use crate::ir::types::{Format, Ty, TypeId};
use crate::settings::FormatLibs;

/// Returns a Rust string literal with every special character escaped.
pub(crate) fn lit(s: &str) -> Literal {
    Literal::string(s)
}

/// Returns an identifier. Every name reaching here went through `ir::names`.
pub(crate) fn ident(s: &str) -> Ident {
    Ident::new(s, Span::call_site())
}

/// Returns the type at `p`, a path of identifiers such as `crate::ids::OrderId` or `::time::Date`.
pub(crate) fn path(p: &str) -> TokenStream {
    let lead = p.starts_with("::").then(|| quote!(::));
    let segs = p.trim_start_matches("::").split("::").map(ident);
    quote!(#lead #(#segs)::*)
}

/// Returns a [`Name`] as a `snake_case` identifier for fields, parameters and functions.
pub(crate) fn snake_ident(n: &Name) -> Ident {
    ident(&snake(n))
}

/// Returns the setter of a builder for `n`: its snake name, with `_` when that is the name of a method of the builder or
/// one that clippy reserves for an iterator.
pub(crate) fn builder_setter(n: &Name) -> Ident {
    let mut setter = snake(n);
    if ["build", "builder", "iter", "new"].contains(&setter.as_str()) {
        setter.push('_');
    }
    ident(&setter)
}

/// Does `tokens` name the identifier `name`, also inside a group?
pub(crate) fn names_ident(tokens: &TokenStream, name: &str) -> bool {
    tokens.clone().into_iter().any(|t| match t {
        proc_macro2::TokenTree::Ident(i) => i == name,
        proc_macro2::TokenTree::Group(g) => names_ident(&g.stream(), name),
        proc_macro2::TokenTree::Punct(_) | proc_macro2::TokenTree::Literal(_) => false,
    })
}

/// Returns a [`Name`] as a `PascalCase` identifier: types and variants.
pub(crate) fn pascal_ident(n: &Name) -> Ident {
    ident(&pascal(n))
}

/// Returns `///` lines (as `#[doc]` attributes) from rustdoc-safe text.
pub(crate) fn docs(d: &str) -> TokenStream {
    let lines = d.lines().map(|l| {
        // Controls such as `\r` never reach a doc comment.
        let l: String = l.chars().filter(|c| !c.is_control()).collect();
        let text = if l.trim().is_empty() { String::new() } else { format!(" {l}") };
        quote!(#[doc = #text])
    });
    quote!(#(#lines)*)
}

/// Returns inner `//!` docs from rustdoc-safe text.
pub(crate) fn inner_docs(d: &str) -> TokenStream {
    let lines = d.lines().map(|l| {
        let l: String = l.chars().filter(|c| !c.is_control()).collect();
        let text = if l.trim().is_empty() { String::new() } else { format!(" {l}") };
        quote!(#![doc = #text])
    });
    quote!(#(#lines)*)
}

/// Docs from spec prose or none. A doc that restates the name of the item is noise.
pub(crate) fn doc_opt(d: Option<&str>) -> TokenStream {
    d.map(str::trim).filter(|d| !d.is_empty()).map(|d| docs(&rustdoc(d))).unwrap_or_default()
}

/// Returns the Rust type of `ty`. Named types get `types::` when `qualify` is set.
pub(crate) fn ty(space: &Space<'_>, t: &Ty, qualify: bool) -> TokenStream {
    let named = |id: TypeId| {
        let n = pascal_ident(&space.types.get(id).name);
        if qualify { quote!(types::#n) } else { quote!(#n) }
    };
    ty_with(space, t, &named)
}

/// Returns [`ty`] with named types written by `named`.
fn ty_with(space: &Space<'_>, t: &Ty, named: &dyn Fn(TypeId) -> TokenStream) -> TokenStream {
    let inner = |x: &Ty| ty_with(space, x, named);
    match t {
        Ty::Bool => quote!(bool),
        Ty::I8 => quote!(i8),
        Ty::I16 => quote!(i16),
        Ty::I32 => quote!(i32),
        Ty::I64 => quote!(i64),
        Ty::U8 => quote!(u8),
        Ty::U16 => quote!(u16),
        Ty::U32 => quote!(u32),
        Ty::U64 => quote!(u64),
        Ty::F32 => quote!(f32),
        Ty::F64 => quote!(f64),
        Ty::Decimal => quote!(::honig::Decimal),
        Ty::Decimal128 => quote!(::honig::Decimal128),
        Ty::String => quote!(String),
        Ty::Bytes => quote!(Vec<u8>),
        Ty::Binary => quote!(::honig::Binary),
        Ty::Format(f) => format_ty(space.libs, *f),
        Ty::Any => quote!(serde_json::Value),
        Ty::Unit => quote!(()),
        Ty::Named(id) => named(*id),
        Ty::Vec(x) => {
            let x = inner(x);
            quote!(Vec<#x>)
        }
        Ty::Array(x, n) => {
            let (x, n) = (inner(x), Literal::usize_unsuffixed(*n));
            quote!([#x; #n])
        }
        Ty::Map(x) => {
            let x = inner(x);
            quote!(std::collections::BTreeMap<String, #x>)
        }
        Ty::Option(x) => {
            let x = inner(x);
            quote!(Option<#x>)
        }
        Ty::Indirect(x) => {
            let x = inner(x);
            quote!(Box<#x>)
        }
        Ty::Tuple(xs) => {
            let xs = xs.iter().map(inner);
            quote!((#(#xs,)*))
        }
    }
}

/// Returns the Rust type of a string format: the library of the target crate or `String`.
pub(crate) fn format_ty(libs: &FormatLibs, f: Format) -> TokenStream {
    library_ty(libs, f).unwrap_or_else(|| text_ty(f))
}

/// Returns Honig type of the text of a format that the crate has no library type for: `::honig::UuidStr` and so
/// on. Only text of the format is one.
fn text_ty(f: Format) -> TokenStream {
    let name = match f {
        Format::Uuid => "UuidStr",
        Format::DateTime => "DateTimeStr",
        Format::Date => "DateStr",
        // Honig's `FullTime` stores a time with its offset with any date library (`library_ty`).
        Format::Time => "FullTime",
        Format::DateTimeLocal => "DateTimeLocalStr",
        Format::TimeLocal => "TimeLocalStr",
        Format::Uri => "UriStr",
        Format::UriReference => "UriReferenceStr",
        Format::Iri => "IriStr",
        Format::IriReference => "IriReferenceStr",
        Format::Ipv4Cidr => "Ipv4CidrStr",
        Format::Ipv6Cidr => "Ipv6CidrStr",
        Format::Decimal => "DecimalStr",
        Format::Decimal128 => "Decimal128Str",
        Format::HttpDate => "HttpDateStr",
        Format::Duration => "DurationStr",
        Format::JsonPointer => "JsonPointerStr",
        Format::RelativeJsonPointer => "RelativeJsonPointerStr",
        Format::Regex => "RegexStr",
        Format::UriTemplate => "UriTemplateStr",
        // Each of these has a type of its own in every crate (`library_ty`).
        Format::Ipv4
        | Format::Ipv6
        | Format::Base64Url
        | Format::Char
        | Format::Email
        | Format::IdnEmail
        | Format::Hostname
        | Format::IdnHostname => return quote!(String),
    };
    let name = ident(name);
    quote!(::honig::#name)
}

/// Returns a format that the target crate has no library for. It is a `::honig::Formatted` text, which parses it.
pub(crate) fn untyped(libs: &FormatLibs, f: Format) -> bool {
    library_ty(libs, f).is_none()
}

/// Returns the type that a format gets from the standard library, Honig or the library of the target crate.
/// `None` for its text.
fn library_ty(libs: &FormatLibs, f: Format) -> Option<TokenStream> {
    if let Some(named) = libs.named.get(&f) {
        return Some(path(named.path()));
    }
    match (f, libs.uuid, libs.jiff) {
        (Format::Char, ..) => Some(quote!(char)),
        // The type features of Honig re-export their crates.
        (Format::Uri, ..) if libs.url => Some(quote!(::honig::url::Url)),
        (Format::Ipv4Cidr, ..) if libs.ipnet => Some(quote!(::honig::ipnet::Ipv4Net)),
        (Format::Ipv6Cidr, ..) if libs.ipnet => Some(quote!(::honig::ipnet::Ipv6Net)),
        (Format::DateTimeLocal, _, true) => Some(quote!(::honig::jiff::civil::DateTime)),
        // The standard library's addresses encode and decode as their text form.
        (Format::Ipv4, ..) => Some(quote!(std::net::Ipv4Addr)),
        (Format::Ipv6, ..) => Some(quote!(std::net::Ipv6Addr)),
        (Format::Base64Url, ..) => Some(quote!(::honig::Base64Url)),
        // Types that only a valid value can be. The `idn` feature of Honig has them. The description turns it on.
        (Format::Email, ..) => Some(quote!(::honig::EmailStr)),
        (Format::IdnEmail, ..) => Some(quote!(::honig::IdnEmailStr)),
        (Format::Hostname, ..) => Some(quote!(::honig::HostnameStr)),
        (Format::IdnHostname, ..) => Some(quote!(::honig::IdnHostnameStr)),
        // `jiff` has no time with an offset. Honig's stores plain numbers, with or without `jiff`.
        (Format::Time, ..) => Some(quote!(::honig::FullTime)),
        (Format::TimeLocal, _, true) => Some(quote!(::honig::jiff::civil::Time)),
        (Format::Uuid, true, _) => Some(quote!(::honig::uuid::Uuid)),
        (Format::DateTime, _, true) => Some(quote!(::honig::jiff::Timestamp)),
        (Format::Date, _, true) => Some(quote!(::honig::jiff::civil::Date)),
        // Without its library a format is its text. Nothing is lost and nothing is added to the crate.
        (Format::Uuid, false, _)
        | (
            Format::Decimal
            | Format::Decimal128
            | Format::HttpDate
            | Format::Duration
            | Format::UriReference
            | Format::Iri
            | Format::IriReference
            | Format::JsonPointer
            | Format::RelativeJsonPointer
            | Format::Regex
            | Format::UriTemplate
            | Format::Uri
            | Format::Ipv4Cidr
            | Format::Ipv6Cidr,
            ..,
        )
        | (Format::DateTime | Format::Date | Format::DateTimeLocal | Format::TimeLocal, _, false) => None,
    }
}

/// Returns the marker in `::honig::__private::formats::format` of a format whose library type accepts more than the format allows.
/// `jiff` accepts `2024-06-19 08:30Z` as a `date-time` and `uuid` accepts `{...}`. `None` for text, the standard
/// library's addresses and Honig's own types: those accept only valid values. A type that the table sets parses
/// text that Honig checked first.
fn validated_format(libs: &FormatLibs, f: Format) -> Option<Ident> {
    let checked = libs.named.contains_key(&f)
        || (libs.jiff && matches!(f, Format::DateTime | Format::DateTimeLocal | Format::TimeLocal | Format::Date))
        || (libs.uuid && f == Format::Uuid)
        || (libs.url && f == Format::Uri)
        || (libs.ipnet && matches!(f, Format::Ipv4Cidr | Format::Ipv6Cidr));
    f.marker().filter(|_| checked).map(ident)
}

/// Returns how `t` stores the text of its checked formats: a `::honig::__private::formats::Holds` that decodes it with each text
/// checked before its library parses it. `None` when `t` contains none. Aliases are followed. A named type carries its
/// own.
pub(crate) fn holds(space: &Space<'_>, t: &Ty) -> Option<TokenStream> {
    let c = quote!(::honig::__private::formats);
    match space.types.unalias(t) {
        Ty::Format(f) => validated_format(space.libs, *f).map(|m| quote!(#c::Text<#c::format::#m>)),
        Ty::Vec(x) => holds(space, x).map(|h| quote!(#c::Many<#h>)),
        Ty::Array(x, n) => {
            let n = Literal::usize_unsuffixed(*n);
            holds(space, x).map(|h| quote!(#c::Exactly<#h, #n>))
        }
        Ty::Map(x) => holds(space, x).map(|h| quote!(#c::Values<#h>)),
        Ty::Option(x) => holds(space, x).map(|h| quote!(#c::Maybe<#h>)),
        Ty::Indirect(x) => holds(space, x).map(|h| quote!(#c::Boxed<#h>)),
        Ty::Tuple(xs) => {
            let each: Vec<Option<TokenStream>> = xs.iter().map(|x| holds(space, x)).collect();
            each.iter().any(Option::is_some).then(|| {
                let each = each.into_iter().map(|h| h.unwrap_or_else(|| quote!(#c::Plain)));
                quote!((#(#each,)*))
            })
        }
        Ty::Bool
        | Ty::I8
        | Ty::I16
        | Ty::I32
        | Ty::I64
        | Ty::U8
        | Ty::U16
        | Ty::U32
        | Ty::U64
        | Ty::F32
        | Ty::F64
        | Ty::Decimal
        | Ty::Decimal128
        | Ty::String
        | Ty::Bytes
        | Ty::Binary
        | Ty::Any
        | Ty::Unit => None,
        // A type of yours with limits decodes from JSON that they check first.
        Ty::Named(id) => {
            let def = space.types.get(*id);
            (def.rust_type.is_some() && def.own.limits() != crate::ir::types::Constraints::default()).then(|| {
                let check = format_ident!("{}", pascal_with(&def.name, "Limits"));
                quote!(#c::Json<super::types::#check>)
            })
        }
    }
}

/// Does `t` mention a named type (needs `types`) or a type of Honig such as `::honig::Binary`?
pub(crate) fn mentions(t: &Ty) -> (bool, bool) {
    let runtime = matches!(
        t,
        Ty::Binary
            | Ty::Decimal
            | Ty::Decimal128
            | Ty::Format(Format::Base64Url | Format::Email | Format::IdnEmail | Format::Hostname | Format::IdnHostname)
    );
    t.children().iter().map(mentions).fold((matches!(t, Ty::Named(_)), runtime), |a, b| (a.0 || b.0, a.1 || b.1))
}

/// Returns a file from its items printed by `prettyplease`. An error when the tokens do not form a file. That is a bug
/// in the generator. `binary`: the crate has no library. So every `pub` becomes `pub(crate)` (`unreachable_pub` of
/// rustc).
pub(crate) fn print(file: &str, tokens: TokenStream, binary: bool) -> Result<String, crate::error::Error> {
    use syn::visit_mut::VisitMut;
    let mut file: syn::File = syn::parse2(group_digits(tokens))
        .map_err(|source| crate::error::Error::Unparsable { file: file.to_owned(), source })?;
    SelfInOwnFields.visit_file_mut(&mut file);
    if binary {
        CrateOnly.visit_file_mut(&mut file);
    }
    Ok(super::macro_text::unparse(file))
}

/// Every `pub` becomes `pub(crate)`.
struct CrateOnly;

impl syn::visit_mut::VisitMut for CrateOnly {
    fn visit_visibility_mut(&mut self, vis: &mut syn::Visibility) {
        if matches!(vis, syn::Visibility::Public(_)) {
            *vis = syn::Visibility::Restricted(syn::VisRestricted {
                pub_token: syn::token::Pub::default(),
                paren_token: syn::token::Paren::default(),
                in_token: None,
                path: Box::new(syn::Path::from(Ident::new("crate", Span::call_site()))),
            });
        }
    }
}

/// Groups the digits of number literals in threes (`clippy::unreadable_literal`). This includes macro arguments
/// because syn leaves those as tokens.
fn group_digits(tokens: TokenStream) -> TokenStream {
    use proc_macro2::{Group, TokenTree};
    tokens
        .into_iter()
        .map(|tt| match tt {
            TokenTree::Group(g) => {
                let mut ng = Group::new(g.delimiter(), group_digits(g.stream()));
                ng.set_span(g.span());
                TokenTree::Group(ng)
            }
            TokenTree::Literal(l) => TokenTree::Literal(match syn::Lit::new(l.clone()) {
                syn::Lit::Int(n) => {
                    syn::LitInt::new(&format!("{}{}", grouped(n.base10_digits()), n.suffix()), l.span()).token()
                }
                syn::Lit::Float(n) => {
                    syn::LitFloat::new(&format!("{}{}", grouped(n.base10_digits()), n.suffix()), l.span()).token()
                }
                // `Lit` is non-exhaustive.
                syn::Lit::Str(_)
                | syn::Lit::ByteStr(_)
                | syn::Lit::CStr(_)
                | syn::Lit::Byte(_)
                | syn::Lit::Char(_)
                | syn::Lit::Bool(_)
                | syn::Lit::Verbatim(_)
                | _ => l,
            }),
            other @ (TokenTree::Ident(_) | TokenTree::Punct(_)) => other,
        })
        .collect()
}

/// Parts with fewer digits stay as they are.
const GROUPED_FROM: usize = 5;
/// Digits per group: thousands.
const GROUP: usize = 3;

/// Returns the digits of a decimal number in groups of three. The integer part goes from the point leftwards. The
/// fraction goes from the point rightwards. The sign and the exponent stay as they are.
fn grouped(number: &str) -> String {
    let (sign, unsigned) = number.split_at(usize::from(number.starts_with('-')));
    let (mantissa, exponent) = unsigned.split_at(unsigned.find(['e', 'E']).unwrap_or(unsigned.len()));
    let (int, fraction) = mantissa.split_once('.').map_or((mantissa, None), |(i, f)| (i, Some(f)));
    let fraction = fraction.map(|f| format!(".{}", in_threes(f, 0))).unwrap_or_default();
    format!("{sign}{}{fraction}{exponent}", in_threes(int, int.len() % GROUP))
}

/// Returns `digits` as a first group of `head` digits (none when 0) and then groups of three joined by `_`.
fn in_threes(digits: &str, head: usize) -> String {
    if digits.len() < GROUPED_FROM {
        return digits.to_owned();
    }
    let starts = std::iter::once(0).filter(|_| head > 0).chain((head..digits.len()).step_by(GROUP));
    let ends = starts.clone().skip(1).chain(std::iter::once(digits.len()));
    starts.zip(ends).map(|(a, b)| digits.get(a..b).unwrap_or_default()).collect::<Vec<_>>().join("_")
}

/// A struct or enum that contains itself refers to itself as `Self` in its fields and in the signatures of its
/// inherent methods (`clippy::use_self`).
struct SelfInOwnFields;

impl syn::visit_mut::VisitMut for SelfInOwnFields {
    fn visit_item_impl_mut(&mut self, i: &mut syn::ItemImpl) {
        let syn::Type::Path(own) = &*i.self_ty else { return };
        let Some(own) = own.path.get_ident().cloned() else { return };
        if i.trait_.is_none() && i.generics.params.is_empty() {
            for item in &mut i.items {
                if let syn::ImplItem::Fn(f) = item {
                    syn::visit_mut::VisitMut::visit_signature_mut(&mut OwnName(&own), &mut f.sig);
                }
            }
        }
    }

    fn visit_item_struct_mut(&mut self, s: &mut syn::ItemStruct) {
        if s.generics.params.is_empty() {
            syn::visit_mut::VisitMut::visit_fields_mut(&mut OwnName(&s.ident), &mut s.fields);
        }
    }

    fn visit_item_enum_mut(&mut self, e: &mut syn::ItemEnum) {
        if e.generics.params.is_empty() {
            for v in &mut e.variants {
                syn::visit_mut::VisitMut::visit_fields_mut(&mut OwnName(&e.ident), &mut v.fields);
            }
        }
    }

    fn visit_item_macro_mut(&mut self, m: &mut syn::ItemMacro) {
        let path = &m.mac.path;
        if super::macro_text::honig_macro(path)
            && path.segments.last().is_some_and(|s| s.ident == "object")
            && let Ok(mut s) = syn::parse2::<syn::ItemStruct>(m.mac.tokens.clone())
        {
            self.visit_item_struct_mut(&mut s);
            m.mac.tokens = s.into_token_stream();
        }
    }
}

/// Turns the type `.0` written without arguments into `Self`.
struct OwnName<'a>(&'a Ident);

impl syn::visit_mut::VisitMut for OwnName<'_> {
    fn visit_type_path_mut(&mut self, t: &mut syn::TypePath) {
        if t.qself.is_none()
            && t.path.leading_colon.is_none()
            && t.path.segments.len() == 1
            && let Some(seg) = t.path.segments.first_mut()
            && seg.ident == *self.0
            && seg.arguments.is_none()
        {
            seg.ident = Ident::new("Self", seg.ident.span());
            return;
        }
        syn::visit_mut::visit_type_path_mut(self, t);
    }
}

/// Words clippy's `doc_markdown` accepts without backticks (its default list).
const VALID_IDENTS: &[&str] = &[
    "KiB",
    "MiB",
    "GiB",
    "TiB",
    "PiB",
    "EiB",
    "DirectX",
    "ECMAScript",
    "GPLv2",
    "GPLv3",
    "GitHub",
    "GitLab",
    "IPv4",
    "IPv6",
    "JavaScript",
    "PostScript",
    "TypeScript",
    "WebAssembly",
    "NaN",
    "NaNs",
    "OAuth",
    "GraphQL",
    "OCaml",
    "OpenGL",
    "OpenSSH",
    "OpenSSL",
    "OpenStreetMap",
    "OpenTelemetry",
    "OpenType",
    "WebGL",
    "WebGPU",
    "WebRTC",
    "WebSocket",
    "WebTransport",
    "TensorFlow",
    "TrueType",
    "iOS",
    "macOS",
    "FreeBSD",
    "NetBSD",
    "OpenBSD",
    "TeX",
    "LaTeX",
    "BibTeX",
    "MinGW",
];

/// Turns spec prose (`CommonMark`) into rustdoc that passes `clippy::doc_markdown` and
/// the rustdoc lints. Identifiers go in backticks and bare URLs in `<...>`. `[` and
/// `<` are escaped. Code blocks are marked `text` so that they never run as doctests.
/// Lazy list continuations are indented.
pub(crate) fn rustdoc(text: &str) -> String {
    let text = &html_to_markdown(text);
    // A link may break across lines, so its brackets are kept wherever the text has one.
    let has_links = text.contains("](");
    let mut out: Vec<String> = vec![];
    let mut fence: Option<String> = None;
    let mut indented_code = false;
    let mut prev_blank = true;
    let mut list_indent: Option<usize> = None;
    for raw in text.trim().lines() {
        let line = raw.trim_end().replace('\t', "    ");
        let t = line.trim_start();
        let indent = line.len() - t.len();
        if let Some(marker) = &fence {
            if t.starts_with(marker.as_str()) {
                out.push(marker.clone());
                fence = None;
            } else {
                out.push(line.clone());
            }
            continue;
        }
        if indented_code {
            if t.is_empty() || indent >= CODE_INDENT {
                out.push(line.get(CODE_INDENT..).unwrap_or("").to_owned());
                continue;
            }
            while out.last().is_some_and(String::is_empty) {
                out.pop();
            }
            out.push("```".to_owned());
            out.push(String::new());
            indented_code = false;
        }
        if let Some(marker) = fence_marker(t) {
            let lang = t.get(marker.len()..).unwrap_or("").trim();
            let rusty = lang.is_empty()
                || lang.split([',', ' ']).any(|w| {
                    matches!(w.trim(), "rust" | "ignore" | "no_run" | "should_panic" | "compile_fail")
                        || w.trim().starts_with("edition")
                });
            out.push(format!("{marker}{}", if rusty { "text" } else { lang }));
            fence = Some(marker);
            prev_blank = false;
            continue;
        }
        if t.is_empty() {
            // One blank line ends a paragraph: HTML blocks leave several.
            if !out.last().is_some_and(String::is_empty) {
                out.push(String::new());
            }
            prev_blank = true;
            list_indent = None;
            continue;
        }
        if indent >= CODE_INDENT && prev_blank && list_indent.is_none() {
            out.push("```text".to_owned());
            out.push(line.get(CODE_INDENT..).unwrap_or("").to_owned());
            indented_code = true;
            continue;
        }
        // A `>` glued to its text (`>Permitted values`) is prose, not a quote that would take the next line in. A
        // quote of Markdown has a space after it.
        let glued = t.starts_with('>') && t.chars().nth(1).is_some_and(|c| !c.is_whitespace() && c != '>');
        let shown =
            if glued { format!("\\>{}", inline(t.get(1..).unwrap_or(""), has_links)) } else { inline(t, has_links) };
        let text_line = if let Some(marker_len) = list_marker(t) {
            list_indent = Some(indent + marker_len);
            format!("{}{shown}", " ".repeat(indent))
        } else if let Some(ci) = list_indent.filter(|_| !prev_blank) {
            // A lazy continuation of a list item: indent it under the item.
            format!("{}{shown}", " ".repeat(ci))
        } else {
            format!("{}{shown}", " ".repeat(indent.min(CODE_INDENT - 1)))
        };
        out.push(text_line);
        prev_blank = false;
    }
    if fence.is_some() || indented_code {
        out.push(fence.unwrap_or_else(|| "```".to_owned()));
    }
    out.join("\n")
}

/// More arguments than this and clippy warns (`too_many_arguments`): a generated function says why it needs them.
pub(crate) const MAX_ARGUMENTS: usize = 7;

/// `CommonMark`: four spaces of indent make a code block. A fence is three or more backticks or tildes. The number
/// of an ordered list has nine digits at most.
const CODE_INDENT: usize = 4;
const FENCE: usize = 3;
const MAX_LIST_DIGITS: usize = 9;

fn fence_marker(t: &str) -> Option<String> {
    let first = t.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let n = t.chars().take_while(|c| *c == first).count();
    (n >= FENCE).then(|| first.to_string().repeat(n))
}

/// Returns the length of a list marker with its trailing space (`- ` or `12. `).
fn list_marker(t: &str) -> Option<usize> {
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return Some("- ".len());
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    let rest = t.get(digits..)?;
    (digits > 0 && digits <= MAX_LIST_DIGITS && (rest.starts_with(". ") || rest.starts_with(") ")))
        .then_some(digits + ". ".len())
}

/// Returns one line of prose. Code spans are kept. Everything else is made lint-clean.
fn inline(line: &str, has_links: bool) -> String {
    let line = if line.matches('`').count() % 2 == 1 { line.replace('`', "'") } else { line.to_owned() };
    let mut out = String::new();
    for (i, seg) in line.split('`').enumerate() {
        if i % 2 == 1 {
            out.push('`');
            out.push_str(seg);
            out.push('`');
        } else {
            out.push_str(&prose(seg, has_links));
        }
    }
    out
}

fn prose(seg: &str, has_links: bool) -> String {
    let mut out = String::new();
    for (i, token) in seg.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&word(token, has_links));
    }
    out
}

fn word(token: &str, has_links: bool) -> String {
    // The text of a link is prose and its target stays as it is.
    if has_links && let Some((text, target)) = token.split_once("](") {
        return match text.rsplit_once('[') {
            Some((before, text)) => format!("{before}[{}]({target}", word(text, has_links)),
            None => format!("{}]({target}", word(text, has_links)),
        };
    }
    // URLs: bare ones become autolinks. Markdown link targets stay as they are.
    if let Some(start) = token.find("http://").or_else(|| token.find("https://")) {
        let (head, url) = token.split_at(start);
        if head.ends_with("](") || head.ends_with('<') {
            return token.to_owned();
        }
        let end = url.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'', '*', '>']).len();
        let (url, tail) = url.split_at(end);
        return format!("{}<{url}>{}", escape(head, has_links), escape(tail, has_links));
    }
    // Emphasis and table cells split words as Markdown does.
    if let Some(at) = token.find(['*', '|']).filter(|_| token.len() > 1) {
        let (before, rest) = token.split_at(at);
        let (mark, after) = rest.split_at(1);
        return format!("{}{mark}{}", word(before, has_links), word(after, has_links));
    }
    // Brackets, quotes and emphasis around a word, and the punctuation after it, stay outside its backticks. A closing
    // parenthesis that the word opened stays inside: `geo.distance()`.
    let core_start = token.find(|c: char| !"!([\"'".contains(c)).unwrap_or(token.len());
    let mut core_end = token
        .char_indices()
        .rev()
        .find(|(_, c)| !".,;:!?)]\"'".contains(*c))
        .map_or(core_start, |(i, c)| i + c.len_utf8());
    core_end = core_end.max(core_start);
    while let Some(closing @ (')' | ']')) = token.get(core_end..).and_then(|t| t.chars().next()) {
        let opening = if closing == ')' { '(' } else { '[' };
        let inside = token.get(core_start..core_end).unwrap_or("");
        if inside.matches(opening).count() <= inside.matches(closing).count() {
            break;
        }
        core_end += 1;
    }
    let head = token.get(..core_start).unwrap_or("");
    let core = token.get(core_start..core_end).unwrap_or("");
    let tail = token.get(core_end..).unwrap_or("");
    if looks_code(core) {
        // Quotes around a code word go inside its backticks: clippy reads `'` beside a backtick as a quoted link.
        if let (Some(head), Some(tail)) = (head.strip_suffix('\''), tail.strip_prefix('\'')) {
            return format!("{}`'{core}'`{}", escape(head, has_links), escape(tail, has_links));
        }
        format!("{}`{core}`{}", escape(head, has_links), escape(tail, has_links))
    } else {
        escape(token, has_links)
    }
}

fn escape(s: &str, has_links: bool) -> String {
    let s = s.replace('<', "&lt;");
    if has_links { s } else { s.replace('[', "\\[").replace(']', "\\]") }
}

/// Returns whether clippy's `doc_markdown` wants this word in backticks.
fn looks_code(w: &str) -> bool {
    if !w.contains(char::is_alphanumeric) || VALID_IDENTS.contains(&w) {
        return false;
    }
    if w.split(['\'', '[', ']', '\\']).any(clippy_flags) {
        return true;
    }
    if w.contains("::") || w.contains('<') || w.contains('>') {
        return true;
    }
    w.split(['-', '/', '.', '\'']).any(|p| {
        let p = p.trim_matches('_');
        if VALID_IDENTS.contains(&p) {
            return false;
        }
        let ident = p.chars().all(|c| c.is_alphanumeric() || c == '_');
        let underscore = ident && p.contains('_');
        let s = p.strip_suffix('s').unwrap_or(p);
        let camel = s.starts_with(|c: char| c.is_uppercase())
            && s.chars().all(char::is_alphanumeric)
            && s.chars().filter(|c| c.is_uppercase()).count() > 1
            && s.chars().any(char::is_lowercase);
        underscore || camel
    })
}

/// Returns whether `clippy::doc_markdown` flags `part`, as its own `check_word` does: it trims what is no letter, digit or
/// `:` from both ends, keeps a `()` after the word, and flags a `snake_case` word, a path with `::`, a `CamelCase`
/// word, a call `f()` and a URL with a path. A word with both `_` and `-` is left alone.
fn clippy_flags(part: &str) -> bool {
    let edge = |c: char| !c.is_alphanumeric() && c != ':';
    let start = part.len() - part.trim_start_matches(edge).len();
    let trimmed = part.trim_matches(edge);
    let called = part.get(start..start + trimmed.len() + "()".len()).filter(|w| w.ends_with("()"));
    let mut w = called.unwrap_or(trimmed);
    if !w.starts_with("::") {
        w = w.strip_prefix(':').unwrap_or(w);
    }
    if !w.ends_with("::") {
        w = w.strip_suffix(':').unwrap_or(w);
    }
    if VALID_IDENTS.contains(&w) || w.chars().all(|c| c == ':') {
        return false;
    }
    let url = w.split_once(":/").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    let underscore = w != "_" && !w.contains("\\_") && w.contains('_');
    if underscore && w != "-" && w.contains('-') && !url {
        return false;
    }
    let camel = !w.starts_with(|c: char| c.is_ascii_digit() || c.is_ascii_lowercase()) && {
        let s = w.strip_suffix('s').unwrap_or(w);
        s.chars().all(char::is_alphanumeric)
            && s.chars().filter(|c| c.is_uppercase()).count() > 1
            && s.chars().any(char::is_lowercase)
    };
    url || underscore || w.contains("::") || camel || w.ends_with("()")
}

/// The HTML elements that a description may use, as the Markdown that each opening and closing tag becomes. A block
/// becomes a blank line, an item a list item and inline markup its Markdown. A tag that is not listed stays text.
const HTML_TAGS: &[(&str, &str, &str)] = &[
    ("p", "\n\n", "\n\n"),
    ("pre", "\n```\n", "\n```\n"),
    ("div", "\n\n", "\n\n"),
    ("ul", "\n\n", "\n\n"),
    ("ol", "\n\n", "\n\n"),
    ("dl", "\n\n", "\n\n"),
    ("dt", "\n\n", ""),
    ("dd", "\n\n", ""),
    ("note", "\n\n", "\n\n"),
    ("important", "\n\n", "\n\n"),
    ("br", "\n\n", ""),
    ("li", "\n- ", ""),
    ("b", "**", "**"),
    ("strong", "**", "**"),
    ("i", "*", "*"),
    ("em", "*", "*"),
    ("code", "`", "`"),
    ("span", "", ""),
    ("u", "", ""),
    ("summary", "", ""),
    ("details", "", ""),
];

/// Returns `text` with its HTML as Markdown: the tags of [`HTML_TAGS`], and `<a href>` as a link. A description that
/// escapes its HTML (`&lt;li&gt;`) means it as HTML too. Code, fenced or in backticks, stays as it is.
fn html_to_markdown(text: &str) -> String {
    if !text.contains(['<', '&']) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<String> = None;
    for line in text.lines() {
        let t = line.trim_start();
        match &fence {
            Some(marker) if t.starts_with(marker.as_str()) => fence = None,
            Some(_) => {}
            None => fence = fence_marker(t),
        }
        if fence.is_some() || fence_marker(t).is_some() {
            out.push_str(line);
        } else {
            for (i, seg) in line.split('`').enumerate() {
                if i > 0 {
                    out.push('`');
                }
                if i % 2 == 1 { out.push_str(seg) } else { out.push_str(&html_line(seg)) }
            }
        }
        out.push('\n');
    }
    // An item whose text starts on the next line (`<li>` and a line break) gets its text on the line of its marker.
    while let Some(at) = out.find("\n- \n") {
        let rest = out.get(at + "\n- \n".len()..).unwrap_or("").trim_start().to_owned();
        out.truncate(at + "\n- ".len());
        out.push_str(&rest);
    }
    out
}

/// The HTML entities that descriptions use, with their characters. Markdown would end a word at each, so they are
/// decoded first. `&amp;` comes last: `&amp;lt;` is the text `&lt;`.
const ENTITIES: [(&str, &str); 10] = [
    ("&lt;", "<"),
    ("&gt;", ">"),
    ("&quot;", "\""),
    ("&#39;", "'"),
    ("&nbsp;", " "),
    ("&reg;", "\u{ae}"),
    ("&copy;", "\u{a9}"),
    ("&trade;", "\u{2122}"),
    ("&mdash;", "\u{2014}"),
    ("&amp;", "&"),
];

/// Returns one line of prose with its HTML tags as Markdown.
fn html_line(seg: &str) -> String {
    let decoded = ENTITIES.iter().fold(seg.to_owned(), |text, (entity, c)| text.replace(entity, c));
    let seg = decoded.as_str();
    let mut out = String::with_capacity(seg.len());
    let mut href: Option<String> = None;
    let mut rest = seg;
    while let Some(open) = rest.find('<') {
        let (before, tag) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = tag.find('>') else {
            rest = tag;
            break;
        };
        let inner = tag.get(1..close).unwrap_or("");
        let closing = inner.starts_with('/');
        let name = inner.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let name = name.to_ascii_lowercase();
        if name == "a" {
            if closing {
                out.push_str(&href.take().map_or_else(String::new, |h| format!("]({h})")));
            } else if let Some(h) = attribute(inner, "href") {
                out.push('[');
                href = Some(h.to_owned());
            }
        } else if let Some((_, opening, closed)) = HTML_TAGS.iter().find(|(n, ..)| *n == name) {
            out.push_str(if closing { closed } else { opening });
        } else {
            out.push_str(tag.get(..=close).unwrap_or(""));
        }
        rest = tag.get(close + 1..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Returns the quoted value of attribute `name` in the inside of a tag.
fn attribute<'a>(inner: &'a str, name: &str) -> Option<&'a str> {
    let after = inner.split_once(&format!("{name}="))?.1;
    let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    after.get(1..)?.split(quote).next()
}

/// Does the type contain a float (and so cannot derive `Eq`)?
pub(crate) fn has_float(space: &Space<'_>, ty: &Ty) -> bool {
    space.has_float(ty)
}

/// Sizes on a 64-bit target written out so that the generated code is the same on every host. That is a pointer or
/// a word, a `String`, `Vec` or `BTreeMap` (three words) and a `serde_json::Value`.
/// How much larger than the next the largest enum variant may be before it is boxed (`clippy::large_enum_variant`
/// warns past 200).
const BOX_MARGIN: usize = 128;

/// Returns which variants to box so that the largest variant is no more than about
/// 128 bytes above the next one. `sizes` contains (unboxed size, boxable part size).
pub(crate) fn box_plan(sizes: &[(usize, Option<usize>)]) -> Vec<bool> {
    let mut boxed = vec![false; sizes.len()];
    if sizes.len() < 2 {
        return boxed;
    }
    loop {
        let eff: Vec<usize> =
            sizes.iter().zip(&boxed).map(|((s, part), b)| if *b { s - part.unwrap_or(0) + WORD } else { *s }).collect();
        let Some((max_i, max)) = eff.iter().copied().enumerate().max_by_key(|(_, s)| *s) else { return boxed };
        let second = eff.iter().enumerate().filter(|(i, _)| *i != max_i).map(|(_, s)| *s).max().unwrap_or(0);
        if max < second + BOX_MARGIN || boxed[max_i] || sizes[max_i].1.is_none_or(|p| p <= WORD) {
            return boxed;
        }
        boxed[max_i] = true;
    }
}

/// Returns a JSON value as an expression building it (no parsing at runtime).
pub(crate) fn json_tokens(v: &serde_json::Value) -> TokenStream {
    match v {
        serde_json::Value::Null => quote!(serde_json::Value::Null),
        serde_json::Value::Bool(b) => quote!(serde_json::Value::Bool(#b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                let l = Literal::i64_suffixed(i);
                quote!(serde_json::Value::from(#l))
            } else if let Some(u) = n.as_u64() {
                let l = Literal::u64_suffixed(u);
                quote!(serde_json::Value::from(#l))
            } else {
                let l = Literal::f64_suffixed(n.as_f64().unwrap_or_default());
                quote!(serde_json::Value::from(#l))
            }
        }
        // `String::new()` for the empty one (clippy `manual_string_new`).
        serde_json::Value::String(t) if t.is_empty() => quote!(serde_json::Value::String(String::new())),
        serde_json::Value::String(t) => {
            let t = lit(t);
            quote!(serde_json::Value::String(#t.to_owned()))
        }
        serde_json::Value::Array(xs) => {
            let xs = xs.iter().map(json_tokens);
            quote!(serde_json::Value::Array(vec![#(#xs),*]))
        }
        serde_json::Value::Object(m) if m.is_empty() => quote!(serde_json::Value::Object(serde_json::Map::new())),
        serde_json::Value::Object(m) => {
            let kv = m.iter().map(|(k, x)| {
                let (k, x) = (lit(k), json_tokens(x));
                quote!((#k.to_owned(), #x))
            });
            quote!(serde_json::Value::Object(serde_json::Map::from_iter([#(#kv),*])))
        }
    }
}

/// Returns the inner lint attributes that every generated file starts with. `deprecated` only when the description
/// deprecates something. Such items warn where you use them and not inside generated code. `too_many_lines` is the
/// one pedantic lint that the description decides. It depends on how many fields and operations a function walks.
/// `missing_errors_doc` because no generated doc is the generator's own.
pub(crate) fn file_allow(deprecated: bool) -> TokenStream {
    let deprecated = deprecated.then(|| quote!(deprecated,));
    quote! {
        #![allow(
            #deprecated
            missing_docs,
            reason = "generated from the OpenAPI description, which may leave items undescribed or deprecate them"
        )]
        #![allow(clippy::too_many_lines, reason = "as long as the description's schemas and operations")]
        #![allow(
            clippy::missing_errors_doc,
            clippy::missing_panics_doc,
            reason = "generated docs contain only the description's own prose"
        )]
        #![allow(
            clippy::init_numbered_fields,
            reason = "a spec default builds its checked type as `Type { 0: value }`, which also works through the alias of a twin"
        )]
        #![allow(
            clippy::struct_excessive_bools,
            clippy::type_complexity,
            reason = "the description decides its flags and how deep its maps and lists nest"
        )]
        #![allow(
            clippy::zero_sized_map_values,
            reason = "a map whose values have only read-only properties sends `{}` for each key in a request"
        )]
    }
}

/// Does the description deprecate a schema, property, operation, parameter,
/// response header or security scheme?
pub(crate) fn has_deprecated(api: &crate::ir::Api) -> bool {
    use crate::ir::types::Kind;
    api.types
        .defs
        .iter()
        .any(|d| d.deprecated || matches!(&d.kind, Kind::Struct(s) if s.fields.iter().any(|f| f.deprecated)))
        || api.schemes.iter().any(|s| s.deprecated)
        || api.http.operations.iter().any(|o| {
            o.deprecated
                || o.params.iter().any(|p| p.deprecated)
                || o.responses.iter().any(|r| r.headers.iter().any(|h| h.deprecated))
        })
}

/// Returns one `match` arm with its patterns joined with `|` and then its body.
pub(crate) fn match_arm(patterns: &[TokenStream], body: &TokenStream) -> TokenStream {
    quote!(#(#patterns)|* => #body,)
}

/// Returns the name of the field that stores the other properties of `s`.
pub(crate) fn extra_field(s: &crate::ir::types::Struct) -> String {
    free_field(s, "additional_properties")
}

/// Returns the field name of pattern `i` (from 0) of `s`: `pattern_1`, ..., with `_` added while a property has it.
pub(crate) fn pattern_field(s: &crate::ir::types::Struct, i: usize) -> Ident {
    ident(&free_field(s, &format!("pattern_{}", i + 1)))
}

/// Returns `base`, with `_` added while a property of `s` has that field name.
pub(crate) fn free_field(s: &crate::ir::types::Struct, base: &str) -> String {
    let mut name = base.to_owned();
    while s.fields.iter().any(|f| snake(&f.name) == name) {
        name.push('_');
    }
    name
}

#[cfg(test)]
mod tests {
    use super::{grouped, lit, rustdoc};

    #[test]
    fn literals_escape_everything() {
        assert_eq!(lit("a\"b\\c\n*/").to_string(), r#""a\"b\\c\n*/""#);
    }

    #[test]
    fn long_numbers_are_grouped_in_threes_from_the_point() {
        assert_eq!(grouped("1234"), "1234");
        assert_eq!(grouped("12345"), "12_345");
        assert_eq!(grouped("9007199254740991"), "9_007_199_254_740_991");
        assert_eq!(grouped("-1048576"), "-1_048_576");
        assert_eq!(grouped("123456.1234567"), "123_456.123_456_7");
        assert_eq!(grouped("1.5e10"), "1.5e10");
    }

    /// A type refers to a generated type or a runtime one when anything it contains does.
    #[test]
    fn a_type_mentions_what_it_holds() {
        use crate::ir::types::{Ty, TypeId};
        let named = Ty::Named(TypeId(0));
        assert_eq!(super::mentions(&Ty::Vec(Box::new(named.clone()))), (true, false));
        assert_eq!(super::mentions(&Ty::Vec(Box::new(Ty::Binary))), (false, true));
        assert_eq!(super::mentions(&Ty::Tuple(vec![named, Ty::Binary])), (true, true));
        assert_eq!(super::mentions(&Ty::Vec(Box::new(Ty::String))), (false, false));
    }

    /// A shared impl gets the `cfg` of its uses when they all have it, and none when one does not.
    #[test]
    fn prose_becomes_lint_clean_rustdoc() {
        assert_eq!(rustdoc("Uses OpenAPI and user_id."), "Uses `OpenAPI` and `user_id`.");
        assert_eq!(rustdoc("See https://example.com/x."), "See <https://example.com/x>.");
        assert_eq!(rustdoc("RFC (https://a.b/c)"), "RFC (<https://a.b/c>)");
        assert_eq!(rustdoc("[docs](https://a.b) and `x_y`"), "[docs](https://a.b) and `x_y`");
        assert_eq!(rustdoc("a [b] c<d"), "a \\[b\\] `c<d`");
        assert_eq!(rustdoc("a < b"), "a &lt; b");
        assert_eq!(rustdoc("List<String> here"), "`List<String>` here");
        assert_eq!(rustdoc("```\nlet x = 1;\n```"), "```text\nlet x = 1;\n```");
        assert_eq!(rustdoc("```json\n{}\n```"), "```json\n{}\n```");
        assert_eq!(rustdoc("text\n\n    code\n\nmore"), "text\n\n```text\ncode\n```\n\nmore");
        assert_eq!(rustdoc("- item\ncontinued"), "- item\n  continued");
        assert_eq!(rustdoc("12. item\ncontinued"), "12. item\n    continued");
        assert_eq!(rustdoc("See a::b and c>d."), "See `a::b` and `c>d`.");
        assert_eq!(rustdoc(". no item\nnext"), ". no item\nnext");
        assert_eq!(rustdoc("GitHub is fine"), "GitHub is fine");
        assert_eq!(rustdoc("CamelCase's API"), "`CamelCase's` API");
        assert_eq!(rustdoc(">Permitted values: a\nnext"), "\\>Permitted values: a\nnext");
        assert_eq!(rustdoc("Use 'CccCampaign' here."), "Use `'CccCampaign'` here.");
    }

    /// One doc string per shape that `clippy::doc_markdown` flagged in public descriptions: HTML becomes Markdown, and a
    /// word glued by `=`, `{}`, `:`, `/`, `*` or `()`, the text of a link, a bold word, an escaped tag, an entity and
    /// letters beside non-ASCII text get the backticks that clippy asks for.
    #[test]
    fn spec_prose_of_every_flagged_shape_becomes_lint_clean() {
        let cases = [
            (
                "<p>See <a href=\"https://a.b/API_ListBuckets.html\">ListBuckets</a>.</p> <p>Next.</p>",
                "See [`ListBuckets`](https://a.b/API_ListBuckets.html).\n\nNext.",
            ),
            ("<ul><li>one_two</li><li>\n ThreeFour</li></ul>", "- `one_two`\n- `ThreeFour`"),
            ("<pre class='x'>curl -X GET 'https://a.b/c'</pre>", "```text\ncurl -X GET 'https://a.b/c'\n```"),
            ("Format: projects/{project_id}/datasets", "Format: `projects/{project_id}/datasets`"),
            ("id=*account_id* and read:tl_articles", "id=*`account_id`* and `read:tl_articles`"),
            ("Call geo.distance() first.", "Call `geo.distance()` first."),
            (
                "[OBError1](#OBError1) and &lt;li&gt;ReadBalances&lt;/li&gt;",
                "[`OBError1`](#OBError1) and\n- `ReadBalances`",
            ),
            ("![bunq_OAuth](https://a.b/c.jpg)", "![`bunq_OAuth`](https://a.b/c.jpg)"),
            ("* **BANK_STATEMENT**: a statement", "* **`BANK_STATEMENT`**: a statement"),
            ("| Account| array[[OBAccount6](#OBAccount6)]|", "| Account| array[[`OBAccount6`](#OBAccount6)]|"),
            ("OAuth\u{8a8d}\u{8a3c} is used", "`OAuth\u{8a8d}\u{8a3c}` is used"),
            ("SmarTrip&reg; card at fabric:/shop/app1", "`SmarTrip\u{ae}` card at `fabric:/shop/app1`"),
        ];
        for (prose, doc) in cases {
            assert_eq!(rustdoc(prose), doc, "{prose}");
        }
    }
}
