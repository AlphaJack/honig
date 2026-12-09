//! Generated files printed by `prettyplease` and the rewrites of their syntax trees that clippy asks for.

use proc_macro2::{Delimiter, Ident, Span, TokenStream, TokenTree};
use quote::ToTokens;

/// Returns a file from its items printed by `prettyplease`. An error when the tokens do not form a file. That is a bug
/// in the generator. `binary`: the crate has no library. So every `pub` becomes `pub(crate)` (`unreachable_pub` of
/// rustc).
///
/// Each item is parsed and printed before the next: the tokens and the syntax trees of two items are alive at a time,
/// not those of a file of hundreds of megabytes. An item ends at a `;` or at a braced group that no `;` follows. An
/// inherent impl that follows one of the same type joins it ([`merge_impls`]).
pub(super) fn print(file: &str, tokens: TokenStream, binary: bool) -> Result<String, crate::error::Error> {
    let mut out = String::new();
    // Where `use ::honig::__private;` goes when an item refers to it: after the inner attributes of the file.
    let (mut used, mut import_at) = (false, 0);
    let mut item = TokenStream::new();
    let mut pending: Option<syn::File> = None;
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
            let mut parsed: syn::File = syn::parse2(std::mem::take(&mut item))
                .map_err(|source| crate::error::Error::Unparsable { file: file.to_owned(), source })?;
            if !parsed.attrs.is_empty() {
                let attrs = std::mem::take(&mut parsed.attrs);
                let head = syn::parse2(quote::quote!(#(#attrs)*))
                    .map_err(|source| crate::error::Error::Unparsable { file: file.to_owned(), source })?;
                out.push_str(&rewritten(head, binary, &mut used));
                import_at = out.len();
            }
            if let Some(last) = &mut pending
                && let ([syn::Item::Impl(before)], [syn::Item::Impl(next)]) =
                    (last.items.as_mut_slice(), parsed.items.as_mut_slice())
                && same_impl(before, next)
            {
                before.items.append(&mut next.items);
                continue;
            }
            if let Some(last) = pending.replace(parsed) {
                out.push_str(&rewritten(last, binary, &mut used));
            }
        }
    }
    if let Some(last) = pending {
        out.push_str(&rewritten(last, binary, &mut used));
    }
    if used {
        let import = syn::parse2(import_private().into_token_stream())
            .map_err(|source| crate::error::Error::Unparsable { file: file.to_owned(), source })?;
        out.insert_str(import_at, &super::macro_text::unparse(import));
    }
    Ok(out)
}

/// Returns `file` printed, with the rewrites that clippy asks for. Sets `used` when it refers to `__private`.
fn rewritten(mut file: syn::File, binary: bool, used: &mut bool) -> String {
    use syn::visit_mut::VisitMut;
    OneImpl.visit_file_mut(&mut file);
    GroupDigits.visit_file_mut(&mut file);
    FlatBlocks.visit_file_mut(&mut file);
    SelfInOwnFields.visit_file_mut(&mut file);
    let mut short = ShortPrivate::default();
    short.visit_file_mut(&mut file);
    *used |= short.used;
    if binary {
        CrateOnly.visit_file_mut(&mut file);
    }
    super::macro_text::unparse(file)
}

/// The items of each inline module with [`merge_impls`] applied.
struct OneImpl;

impl syn::visit_mut::VisitMut for OneImpl {
    fn visit_item_mod_mut(&mut self, m: &mut syn::ItemMod) {
        syn::visit_mut::visit_item_mod_mut(self, m);
        if let Some((_, items)) = &mut m.content {
            merge_impls(items);
        }
    }
}

/// Moves the items of an inherent impl into the one right before it of the same type: `impl T { a } impl T { b }`
/// becomes `impl T { a b }`.
fn merge_impls(items: &mut Vec<syn::Item>) {
    let mut merged: Vec<syn::Item> = Vec::with_capacity(items.len());
    for item in std::mem::take(items) {
        match (merged.last_mut(), item) {
            (Some(syn::Item::Impl(before)), syn::Item::Impl(mut next)) if same_impl(before, &next) => {
                before.items.append(&mut next.items);
            }
            (_, item) => merged.push(item),
        }
    }
    *items = merged;
}

/// Returns whether `a` and `b` are inherent impls of one type with the same generics and attributes.
fn same_impl(a: &syn::ItemImpl, b: &syn::ItemImpl) -> bool {
    let key = |i: &syn::ItemImpl| {
        let (attrs, generics, ty) = (&i.attrs, &i.generics, &i.self_ty);
        i.trait_.is_none().then(|| quote::quote!(#(#attrs)* #generics #ty).to_string())
    };
    key(a).is_some_and(|k| key(b).is_some_and(|other| k == other))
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

/// `::honig::__private::x` becomes `__private::x`, in macro arguments too, and each module that refers to `__private`
/// imports it once: a nested one here, a file in [`print()`]. A snake-case name never starts with `_`, so no item of a
/// description shadows it. `self::X` becomes `X` (`unused_qualifications` of rustc): an operation's module refers to its
/// own `Params` and `Response`, and the generics of generated code are single letters, so none shadows them.
#[derive(Default)]
struct ShortPrivate {
    /// Whether the module being visited refers to `__private`.
    used: bool,
}

impl syn::visit_mut::VisitMut for ShortPrivate {
    fn visit_path_mut(&mut self, p: &mut syn::Path) {
        let private = p.leading_colon.is_some()
            && p.segments.len() > 2
            && p.segments[0].ident == "honig"
            && p.segments[1].ident == "__private";
        if private {
            p.leading_colon = None;
            p.segments = std::mem::take(&mut p.segments).into_iter().skip(1).collect();
            self.used = true;
        } else if p.leading_colon.is_none() && p.segments.len() > 1 && p.segments[0].ident == "self" {
            p.segments = std::mem::take(&mut p.segments).into_iter().skip(1).collect();
        }
        syn::visit_mut::visit_path_mut(self, p);
    }

    fn visit_type_path_mut(&mut self, t: &mut syn::TypePath) {
        let n = t.path.segments.len();
        syn::visit_mut::visit_type_path_mut(self, t);
        shift_qself(t.qself.as_mut(), n - t.path.segments.len());
    }

    fn visit_expr_path_mut(&mut self, e: &mut syn::ExprPath) {
        let n = e.path.segments.len();
        syn::visit_mut::visit_expr_path_mut(self, e);
        shift_qself(e.qself.as_mut(), n - e.path.segments.len());
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        syn::visit_mut::visit_macro_mut(self, m);
        m.tokens = short_private(std::mem::take(&mut m.tokens), &mut self.used);
    }

    fn visit_item_mod_mut(&mut self, m: &mut syn::ItemMod) {
        let outer = std::mem::take(&mut self.used);
        syn::visit_mut::visit_item_mod_mut(self, m);
        if let (true, Some((_, items))) = (self.used, &mut m.content) {
            items.insert(0, import_private());
        }
        self.used = outer;
    }
}

/// Moves the trait of `<T as Trait>::x` back by the `dropped` segments that [`ShortPrivate`] took from its path.
fn shift_qself(qself: Option<&mut syn::QSelf>, dropped: usize) {
    if let Some(q) = qself {
        q.position -= dropped;
    }
}

/// `use ::honig::__private;`
fn import_private() -> syn::Item {
    let ident = |name: &str| Ident::new(name, Span::call_site());
    syn::Item::Use(syn::ItemUse {
        attrs: vec![],
        vis: syn::Visibility::Inherited,
        use_token: syn::token::Use::default(),
        leading_colon: Some(syn::token::PathSep::default()),
        tree: syn::UseTree::Path(syn::UsePath {
            ident: ident("honig"),
            colon2_token: syn::token::PathSep::default(),
            tree: Box::new(syn::UseTree::Name(syn::UseName { ident: ident("__private") })),
        }),
        semi_token: syn::token::Semi::default(),
    })
}

/// The tokens of `::honig::__private` in macro arguments.
const PRIVATE_PATH: &[&str] = &[":", ":", "honig", ":", ":", "__private"];

/// Returns `tokens` with each `::honig::__private` as `__private`, as [`ShortPrivate`] does in a syntax tree. Sets `used`
/// when it shortens one.
fn short_private(tokens: TokenStream, used: &mut bool) -> TokenStream {
    use proc_macro2::{Group, TokenTree};
    let mut out: Vec<TokenTree> = vec![];
    for tt in tokens {
        let tt = match tt {
            TokenTree::Group(g) => {
                let mut ng = Group::new(g.delimiter(), short_private(g.stream(), used));
                ng.set_span(g.span());
                TokenTree::Group(ng)
            }
            other @ (TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_)) => other,
        };
        out.push(tt);
        let Some(start) = out.len().checked_sub(PRIVATE_PATH.len()) else { continue };
        // A path that follows a name, as in `a::honig::__private`, does not start at the crate root.
        let after_name = start.checked_sub(1).is_some_and(|i| matches!(out[i], TokenTree::Ident(_)));
        if !after_name && out[start..].iter().zip(PRIVATE_PATH).all(|(t, p)| t.to_string() == *p) {
            out.drain(start..out.len() - 1);
            *used = true;
        }
    }
    out.into_iter().collect()
}

/// Every `pub` becomes `pub(crate)`, in the arguments of macros too, such as the struct and fields of `object!`.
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

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        crate_only(&mut m.tokens);
    }
}

/// Makes each bare `pub` of `tokens` `pub(crate)`, as [`CrateOnly`] does in a syntax tree.
fn crate_only(tokens: &mut TokenStream) {
    let mut out = Vec::new();
    let mut iter = std::mem::take(tokens).into_iter().peekable();
    while let Some(tt) = iter.next() {
        match tt {
            TokenTree::Group(g) => {
                let mut stream = g.stream();
                crate_only(&mut stream);
                let mut ng = proc_macro2::Group::new(g.delimiter(), stream);
                ng.set_span(g.span());
                out.push(TokenTree::Group(ng));
            }
            TokenTree::Ident(i) if i == "pub" => {
                let restricted =
                    matches!(iter.peek(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis);
                out.push(TokenTree::Ident(i));
                if !restricted {
                    out.push(TokenTree::Group(proc_macro2::Group::new(
                        Delimiter::Parenthesis,
                        TokenStream::from(TokenTree::Ident(Ident::new("crate", Span::call_site()))),
                    )));
                }
            }
            other @ (TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_)) => out.push(other),
        }
    }
    *tokens = out.into_iter().collect();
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
    use super::{grouped, print};

    #[test]
    fn long_numbers_are_grouped_in_threes_from_the_point() {
        assert_eq!(grouped("1234"), "1234");
        assert_eq!(grouped("12345"), "12_345");
        assert_eq!(grouped("9007199254740991"), "9_007_199_254_740_991");
        assert_eq!(grouped("-1048576"), "-1_048_576");
        assert_eq!(grouped("123456.1234567"), "123_456.123_456_7");
        assert_eq!(grouped("1.5e10"), "1.5e10");
    }

    /// Inherent impls of one type in a row become one, at the top of a file and in a module. A trait impl or one of
    /// another type between them keeps them apart.
    #[test]
    fn impls_of_one_type_in_a_row_are_one() {
        let tokens = quote::quote! {
            impl A { fn a() {} }
            impl A { fn b() {} }
            impl Clone for A { fn clone(&self) -> Self { Self } }
            impl A { fn c() {} }
            mod m {
                impl B { fn a() {} }
                impl B { fn b() {} }
            }
        };
        let printed = print("a.rs", tokens, false).unwrap();
        assert_eq!(printed.matches("impl A {").count(), 2, "{printed}");
        assert_eq!(printed.matches("impl B {").count(), 1, "{printed}");
    }
}
