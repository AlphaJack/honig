//! Generated files printed by `prettyplease` and the rewrites of their syntax trees that clippy asks for.

use proc_macro2::{Delimiter, Ident, Span, TokenStream, TokenTree};
use quote::ToTokens;

/// Returns a file from its items printed by `prettyplease`. An error when the tokens do not form a file. That is a bug
/// in the generator. `binary`: the crate has no library. So every `pub` becomes `pub(crate)` (`unreachable_pub` of
/// rustc).
///
/// Each item is parsed and printed before the next: the tokens and the syntax tree of one item are alive at a time,
/// not those of a file of hundreds of megabytes. An item ends at a `;` or at a braced group that no `;` follows.
pub(super) fn print(file: &str, tokens: TokenStream, binary: bool) -> Result<String, crate::error::Error> {
    let mut out = String::new();
    let mut item = TokenStream::new();
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        let ends = match &token {
            TokenTree::Punct(p) => p.as_char() == ';',
            TokenTree::Group(g) => {
                g.delimiter() == Delimiter::Brace
                    && !matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ';')
            }
            TokenTree::Ident(_) | TokenTree::Literal(_) => false,
        };
        item.extend([token]);
        if ends || tokens.peek().is_none() {
            let parsed = syn::parse2(std::mem::take(&mut item))
                .map_err(|source| crate::error::Error::Unparsable { file: file.to_owned(), source })?;
            out.push_str(&rewritten(parsed, binary));
        }
    }
    Ok(out)
}

/// Returns `file` printed, with the rewrites that clippy asks for.
fn rewritten(mut file: syn::File, binary: bool) -> String {
    use syn::visit_mut::VisitMut;
    GroupDigits.visit_file_mut(&mut file);
    FlatBlocks.visit_file_mut(&mut file);
    SelfInOwnFields.visit_file_mut(&mut file);
    if binary {
        CrateOnly.visit_file_mut(&mut file);
    }
    super::macro_text::unparse(file)
}

/// A block whose only statement is a plain block takes the statements of that block: `if c { { a; b } }` becomes
/// `if c { a; b }`.
struct FlatBlocks;

impl syn::visit_mut::VisitMut for FlatBlocks {
    fn visit_block_mut(&mut self, b: &mut syn::Block) {
        while let [syn::Stmt::Expr(syn::Expr::Block(inner), None)] = b.stmts.as_mut_slice()
            && inner.attrs.is_empty()
            && inner.label.is_none()
        {
            b.stmts = std::mem::take(&mut inner.block.stmts);
        }
        syn::visit_mut::visit_block_mut(self, b);
    }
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

/// Groups the digits of number literals in threes (`clippy::unreadable_literal`), in the arguments of macros and
/// attributes too, which syn leaves as tokens.
struct GroupDigits;

impl syn::visit_mut::VisitMut for GroupDigits {
    fn visit_lit_int_mut(&mut self, n: &mut syn::LitInt) {
        *n = syn::LitInt::new(&format!("{}{}", grouped(n.base10_digits()), n.suffix()), n.span());
    }

    fn visit_lit_float_mut(&mut self, n: &mut syn::LitFloat) {
        *n = syn::LitFloat::new(&format!("{}{}", grouped(n.base10_digits()), n.suffix()), n.span());
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        group_digits(&mut m.tokens);
    }

    fn visit_meta_mut(&mut self, meta: &mut syn::Meta) {
        match meta {
            syn::Meta::List(list) => group_digits(&mut list.tokens),
            syn::Meta::Path(_) | syn::Meta::NameValue(_) => syn::visit_mut::visit_meta_mut(self, meta),
        }
    }
}

/// Groups the digits of the number literals of `tokens` in threes, as [`GroupDigits`] does in a syntax tree.
fn group_digits(tokens: &mut TokenStream) {
    use proc_macro2::{Group, TokenTree};
    *tokens = std::mem::take(tokens)
        .into_iter()
        .map(|tt| match tt {
            TokenTree::Group(g) => {
                let mut stream = g.stream();
                group_digits(&mut stream);
                let mut ng = Group::new(g.delimiter(), stream);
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
        .collect();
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

#[cfg(test)]
mod tests {
    use super::grouped;

    #[test]
    fn long_numbers_are_grouped_in_threes_from_the_point() {
        assert_eq!(grouped("1234"), "1234");
        assert_eq!(grouped("12345"), "12_345");
        assert_eq!(grouped("9007199254740991"), "9_007_199_254_740_991");
        assert_eq!(grouped("-1048576"), "-1_048_576");
        assert_eq!(grouped("123456.1234567"), "123_456.123_456_7");
        assert_eq!(grouped("1.5e10"), "1.5e10");
    }
}
