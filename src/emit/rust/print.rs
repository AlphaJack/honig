//! Generated files printed by `prettyplease` and the rewrites of their syntax trees that clippy asks for.

use std::collections::BTreeSet;

use proc_macro2::{Delimiter, Ident, Span, TokenStream, TokenTree};
use quote::ToTokens;

/// Returns a file from its items printed by `prettyplease`. An error when the tokens do not form a file. That is a bug
/// in the generator. `binary`: the crate has no library. So every `pub` becomes `pub(crate)` (`unreachable_pub` of
/// rustc).
///
/// Each item is parsed once ([`split`]) and printed alone. An inherent impl that follows one of the same type joins it
/// ([`merge_impls`]).
pub(super) fn print(file: &str, tokens: TokenStream, binary: bool) -> Result<String, crate::error::Error> {
    print_parts(file, vec![(None, tokens)], binary).map(|(out, _)| out)
}

/// Returns a file printed from `parts` as [`print()`] does, and the byte range of each part that has an entry. An impl
/// never joins one of another part.
pub(super) fn print_parts(
    file: &str,
    parts: Vec<super::Part>,
    binary: bool,
) -> Result<super::Text, crate::error::Error> {
    let mut taken = Taken { out: BTreeSet::new(), generics: vec![] };
    let mut parsed = Vec::with_capacity(parts.len());
    for (entry, tokens) in parts {
        let mut items = split(file, tokens)?;
        for item in &mut items {
            syn::visit_mut::VisitMut::visit_file_mut(&mut taken, item);
        }
        parsed.push((entry, items));
    }
    let private = Private { taken: &taken.out, names: BTreeSet::new(), whole: false, generics: vec![] };
    let mut printer = Printer { file, binary, out: String::new(), private, import_at: 0, pending: None };
    let mut ranges = vec![];
    let mut open: Option<(usize, super::Entry)> = None;
    for (entry, items) in parsed {
        printer.flush();
        if let Some((start, entry)) = open.take() {
            ranges.push((start..printer.out.len(), entry));
        }
        open = entry.map(|entry| (printer.out.len(), entry));
        printer.items(items)?;
    }
    printer.flush();
    ranges.extend(open.map(|(start, entry)| (start..printer.out.len(), entry)));
    let Printer { mut out, private, import_at, .. } = printer;
    if let Some(import) = private.import() {
        let import = syn::parse2(import.into_token_stream())
            .map_err(|source| crate::error::Error::Unparsable { file: file.to_owned(), source })?;
        let import = super::macro_text::unparse(import);
        out.insert_str(import_at, &import);
        let shift = |at: usize| if at >= import_at { at + import.len() } else { at };
        for (range, _) in &mut ranges {
            *range = shift(range.start)..shift(range.end);
        }
    }
    Ok((out, ranges))
}

/// A file as it is printed.
struct Printer<'a> {
    file: &'a str,
    binary: bool,
    out: String,
    /// The items of `__private` that the file refers to.
    private: Private<'a>,
    /// Where the import of `__private` goes when an item refers to it: after the inner attributes of the file.
    import_at: usize,
    /// The last item, not printed yet: an inherent impl that follows may join it.
    pending: Option<syn::File>,
}

impl Printer<'_> {
    /// Prints `items`, but the last, which stays pending.
    fn items(&mut self, items: Vec<syn::File>) -> Result<(), crate::error::Error> {
        let unparsable = |source| crate::error::Error::Unparsable { file: self.file.to_owned(), source };
        for mut parsed in items {
            if !parsed.attrs.is_empty() {
                let attrs = std::mem::take(&mut parsed.attrs);
                let head = syn::parse2(quote::quote!(#(#attrs)*)).map_err(unparsable)?;
                self.out.push_str(&rewritten(head, self.binary, &mut self.private));
                // `prettyplease` ends a file of inner attributes alone with no newline when the last fits a line.
                if !self.out.ends_with('\n') {
                    self.out.push('\n');
                }
                self.import_at = self.out.len();
            }
            if let Some(last) = self.pending.as_mut()
                && let ([syn::Item::Impl(before)], [syn::Item::Impl(next)]) =
                    (last.items.as_mut_slice(), parsed.items.as_mut_slice())
                && same_impl(before, next)
            {
                before.items.append(&mut next.items);
                continue;
            }
            if let Some(last) = self.pending.replace(parsed) {
                self.out.push_str(&rewritten(last, self.binary, &mut self.private));
            }
        }
        Ok(())
    }

    /// Prints the pending item.
    fn flush(&mut self) {
        if let Some(last) = self.pending.take() {
            self.out.push_str(&rewritten(last, self.binary, &mut self.private));
        }
    }
}

/// Returns the items of `tokens`, each parsed alone. An item ends at a `;` or at a braced group that no `;` follows.
fn split(file: &str, tokens: TokenStream) -> Result<Vec<syn::File>, crate::error::Error> {
    let unparsable = |source| crate::error::Error::Unparsable { file: file.to_owned(), source };
    let mut out = vec![];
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
            out.push(syn::parse2(std::mem::take(&mut item)).map_err(unparsable)?);
        }
    }
    Ok(out)
}

/// Returns `file` printed, with the rewrites that clippy asks for. Adds the items of `__private` it refers to to
/// `private`.
fn rewritten(mut file: syn::File, binary: bool, private: &mut Private<'_>) -> String {
    use syn::visit_mut::VisitMut;
    OneImpl.visit_file_mut(&mut file);
    GroupDigits.visit_file_mut(&mut file);
    FlatBlocks.visit_file_mut(&mut file);
    SelfInOwnFields.visit_file_mut(&mut file);
    ShortPaths::new(private).visit_file_mut(&mut file);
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

/// The paths that [`ShortPaths`] shortens to their last name, with the import that each needs: `leading` when the path
/// starts with `::`.
const SHORT: &[(bool, &[&str])] = &[
    (true, &["honig", "__private"]),
    (true, &["honig", "http"]),
    (false, &["super", "super", "client"]),
    (false, &["super", "super", "server"]),
];

/// `::honig::__private::x` becomes `x`, in macro arguments too, and each module imports the items of `__private` it
/// refers to once: a nested one here, a file in [`print()`]. A path keeps `__private::` when its item's name is any other
/// identifier of the file ([`Private::taken`]) or a generic parameter in scope, so no import shadows a name or is
/// shadowed by one. Inside a nested
/// module, the other paths of [`SHORT`] become their last name, unless an item of that module has the name. `self::X`
/// becomes `X` (`unused_qualifications` of rustc): an operation's module refers to its own `Params` and `Response`, and
/// the generics of generated code are single letters, so none shadows them.
struct ShortPaths<'p, 'a> {
    /// Which paths of [`SHORT`] the module being visited refers to. `__private` has its own [`Private`].
    used: [bool; SHORT.len()],
    /// Which paths of [`SHORT`] stay whole in the module being visited: the others in a file, and those it has an item
    /// of the same name for.
    whole: [bool; SHORT.len()],
    /// The items of `__private` that the module being visited refers to.
    private: &'p mut Private<'a>,
}

impl<'p, 'a> ShortPaths<'p, 'a> {
    fn new(private: &'p mut Private<'a>) -> Self {
        Self { used: [false; SHORT.len()], whole: std::array::from_fn(|i| i > 0), private }
    }

    /// The index in [`SHORT`] of the path that `p` starts with and goes past.
    fn short(&self, p: &syn::Path) -> Option<usize> {
        SHORT.iter().enumerate().position(|(i, (leading, names))| {
            !self.whole[i]
                && p.leading_colon.is_some() == *leading
                && p.segments.len() > names.len()
                && p.segments.iter().zip(*names).all(|(s, n)| s.ident == n)
        })
    }
}

impl syn::visit_mut::VisitMut for ShortPaths<'_, '_> {
    fn visit_path_mut(&mut self, p: &mut syn::Path) {
        if let Some(i) = self.short(p) {
            p.leading_colon = None;
            p.segments = std::mem::take(&mut p.segments).into_iter().skip(SHORT[i].1.len() - 1).collect();
            self.used[i] = true;
        }
        if p.leading_colon.is_none() && p.segments.len() > 1 && p.segments[0].ident == "__private" {
            if self.private.shortens(&p.segments[1].ident.to_string()) {
                p.segments = std::mem::take(&mut p.segments).into_iter().skip(1).collect();
            }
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
        m.tokens = short_paths(std::mem::take(&mut m.tokens), self.whole, &mut self.used, self.private);
    }

    fn visit_item_mut(&mut self, i: &mut syn::Item) {
        let outer = self.private.generics.len();
        self.private.generics.extend(item_generics(i).into_iter().flat_map(generic_names));
        syn::visit_mut::visit_item_mut(self, i);
        self.private.generics.truncate(outer);
    }

    fn visit_impl_item_mut(&mut self, i: &mut syn::ImplItem) {
        let outer = self.private.generics.len();
        self.private.generics.extend(impl_item_generics(i).into_iter().flat_map(generic_names));
        syn::visit_mut::visit_impl_item_mut(self, i);
        self.private.generics.truncate(outer);
    }

    fn visit_trait_item_mut(&mut self, i: &mut syn::TraitItem) {
        let outer = self.private.generics.len();
        self.private.generics.extend(trait_item_generics(i).into_iter().flat_map(generic_names));
        syn::visit_mut::visit_trait_item_mut(self, i);
        self.private.generics.truncate(outer);
    }

    fn visit_item_mod_mut(&mut self, m: &mut syn::ItemMod) {
        let Some((_, items)) = &m.content else { return };
        let defined: Vec<String> = items.iter().flat_map(item_names).collect();
        let whole = std::array::from_fn(|i| SHORT[i].1.last().is_some_and(|n| defined.iter().any(|d| d == n)));
        let outer = (std::mem::take(&mut self.used), std::mem::replace(&mut self.whole, whole));
        let names = std::mem::take(&mut self.private.names);
        let kept = std::mem::take(&mut self.private.whole);
        syn::visit_mut::visit_item_mod_mut(self, m);
        if let Some((_, items)) = &mut m.content {
            let private = self.private.import();
            let imports = SHORT.iter().zip(self.used).skip(1).filter(|(_, used)| *used).map(|(path, _)| import(*path));
            items.splice(0..0, private.into_iter().chain(imports));
        }
        (self.used, self.whole) = outer;
        self.private.names = names;
        self.private.whole = kept;
    }
}

/// The names that `item` adds to its module.
fn item_names(item: &syn::Item) -> Vec<String> {
    fn tree(t: &syn::UseTree, out: &mut Vec<String>) {
        match t {
            syn::UseTree::Path(p) => tree(&p.tree, out),
            syn::UseTree::Name(n) => out.push(n.ident.to_string()),
            syn::UseTree::Rename(r) => out.push(r.rename.to_string()),
            syn::UseTree::Group(g) => g.items.iter().for_each(|t| tree(t, out)),
            syn::UseTree::Glob(_) => {}
        }
    }
    let ident = match item {
        syn::Item::Const(i) => &i.ident,
        syn::Item::Enum(i) => &i.ident,
        syn::Item::ExternCrate(i) => i.rename.as_ref().map_or(&i.ident, |(_, r)| r),
        syn::Item::Fn(i) => &i.sig.ident,
        syn::Item::Mod(i) => &i.ident,
        syn::Item::Static(i) => &i.ident,
        syn::Item::Struct(i) => &i.ident,
        syn::Item::Trait(i) => &i.ident,
        syn::Item::TraitAlias(i) => &i.ident,
        syn::Item::Type(i) => &i.ident,
        syn::Item::Union(i) => &i.ident,
        syn::Item::Macro(syn::ItemMacro { ident: Some(i), .. }) => i,
        syn::Item::Use(u) => {
            let mut out = vec![];
            tree(&u.tree, &mut out);
            return out;
        }
        syn::Item::ForeignMod(_) | syn::Item::Impl(_) | syn::Item::Macro(_) | syn::Item::Verbatim(_) | _ => {
            return vec![];
        }
    };
    vec![ident.to_string()]
}

/// Moves the trait of `<T as Trait>::x` back by the `dropped` segments that [`ShortPaths`] took from its path.
fn shift_qself(qself: Option<&mut syn::QSelf>, dropped: usize) {
    if let Some(q) = qself {
        q.position -= dropped;
    }
}

/// The items of `__private` that a module refers to.
struct Private<'a> {
    /// The identifiers of the file that an import could shadow or be shadowed by ([`Taken`]): a path to an item of one
    /// of these names keeps `__private::`.
    taken: &'a BTreeSet<String>,
    /// The generic parameters in scope: a path to an item of one of these names keeps `__private::` there.
    generics: Vec<String>,
    /// The items that the module refers to by their name.
    names: BTreeSet<String>,
    /// Whether a path in the module keeps `__private::`.
    whole: bool,
}

impl Private<'_> {
    /// Whether a path to the item `name` of `__private` drops `__private::`. Records the name, or that the path stays
    /// whole.
    fn shortens(&mut self, name: &str) -> bool {
        let shortens =
            !self.taken.contains(name) && !self.generics.iter().any(|g| g == name) && !name.starts_with("r#");
        if shortens {
            self.names.insert(name.to_owned());
        } else {
            self.whole = true;
        }
        shortens
    }

    /// `use ::honig::__private::{self, a, b};` with `self` when a path stays whole, `None` when the module refers to
    /// no item of `__private`.
    fn import(&self) -> Option<syn::Item> {
        let names = self.names.iter().map(|n| super::syntax::ident(n));
        let tree = match (self.whole, self.names.is_empty()) {
            (false, true) => return None,
            (true, true) => quote::quote!(__private),
            (true, false) => quote::quote!(__private::{self, #(#names),*}),
            (false, false) => quote::quote!(__private::{#(#names),*}),
        };
        syn::parse2(quote::quote!(use ::honig::#tree;)).ok()
    }
}

/// The identifiers of a file that [`Private::taken`] stores: all but those after the first name of a path and the
/// generic parameters inside their own item. A generic shadows an import only there.
struct Taken {
    out: BTreeSet<String>,
    /// The generic parameters in scope.
    generics: Vec<String>,
}

// `VisitMut` on a parsed copy: syn's `visit` feature stays off.
impl syn::visit_mut::VisitMut for Taken {
    fn visit_ident_mut(&mut self, i: &mut Ident) {
        let name = i.to_string();
        if !self.generics.contains(&name) {
            self.out.insert(name);
        }
    }

    /// Only the first name of a path is looked up in the module: `::honig::Keyword` and `__private::fail` leave
    /// `Keyword` and `fail` free.
    fn visit_path_mut(&mut self, p: &mut syn::Path) {
        for (i, segment) in p.segments.iter_mut().enumerate() {
            if i == 0 && p.leading_colon.is_none() {
                self.visit_ident_mut(&mut segment.ident);
            }
            self.visit_path_arguments_mut(&mut segment.arguments);
        }
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        self.visit_path_mut(&mut m.path);
        taken_names(m.tokens.clone(), &mut self.out);
    }

    fn visit_item_mut(&mut self, i: &mut syn::Item) {
        let outer = self.generics.len();
        self.generics.extend(item_generics(i).into_iter().flat_map(generic_names));
        syn::visit_mut::visit_item_mut(self, i);
        self.generics.truncate(outer);
    }

    fn visit_impl_item_mut(&mut self, i: &mut syn::ImplItem) {
        let outer = self.generics.len();
        self.generics.extend(impl_item_generics(i).into_iter().flat_map(generic_names));
        syn::visit_mut::visit_impl_item_mut(self, i);
        self.generics.truncate(outer);
    }

    fn visit_trait_item_mut(&mut self, i: &mut syn::TraitItem) {
        let outer = self.generics.len();
        self.generics.extend(trait_item_generics(i).into_iter().flat_map(generic_names));
        syn::visit_mut::visit_trait_item_mut(self, i);
        self.generics.truncate(outer);
    }
}

/// The generics that `item` declares for itself and what it contains.
fn item_generics(item: &syn::Item) -> Option<&syn::Generics> {
    match item {
        syn::Item::Enum(i) => Some(&i.generics),
        syn::Item::Fn(i) => Some(&i.sig.generics),
        syn::Item::Impl(i) => Some(&i.generics),
        syn::Item::Struct(i) => Some(&i.generics),
        syn::Item::Trait(i) => Some(&i.generics),
        syn::Item::TraitAlias(i) => Some(&i.generics),
        syn::Item::Type(i) => Some(&i.generics),
        syn::Item::Union(i) => Some(&i.generics),
        syn::Item::Const(_)
        | syn::Item::ExternCrate(_)
        | syn::Item::ForeignMod(_)
        | syn::Item::Macro(_)
        | syn::Item::Mod(_)
        | syn::Item::Static(_)
        | syn::Item::Use(_)
        | syn::Item::Verbatim(_)
        | _ => None,
    }
}

/// The generics that an item of an impl declares.
fn impl_item_generics(item: &syn::ImplItem) -> Option<&syn::Generics> {
    match item {
        syn::ImplItem::Const(i) => Some(&i.generics),
        syn::ImplItem::Fn(i) => Some(&i.sig.generics),
        syn::ImplItem::Type(i) => Some(&i.generics),
        syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) | _ => None,
    }
}

/// The generics that an item of a trait declares.
fn trait_item_generics(item: &syn::TraitItem) -> Option<&syn::Generics> {
    match item {
        syn::TraitItem::Const(i) => Some(&i.generics),
        syn::TraitItem::Fn(i) => Some(&i.sig.generics),
        syn::TraitItem::Type(i) => Some(&i.generics),
        syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => None,
    }
}

/// The names of the type and const parameters of `generics`.
fn generic_names(generics: &syn::Generics) -> impl Iterator<Item = String> + '_ {
    generics.params.iter().filter_map(|p| match p {
        syn::GenericParam::Type(t) => Some(t.ident.to_string()),
        syn::GenericParam::Const(c) => Some(c.ident.to_string()),
        syn::GenericParam::Lifetime(_) => None,
    })
}

/// Adds to `out` each identifier of `tokens`, but those right after `__private::`.
fn taken_names(tokens: TokenStream, out: &mut BTreeSet<String>) {
    let mut last: [Option<String>; 3] = Default::default();
    for tt in tokens {
        let text = match &tt {
            TokenTree::Group(g) => {
                taken_names(g.stream(), out);
                None
            }
            TokenTree::Ident(i) => {
                let name = i.to_string();
                if !matches!(&last, [Some(p), Some(a), Some(b)] if p == "__private" && a == ":" && b == ":") {
                    out.insert(name.clone());
                }
                Some(name)
            }
            TokenTree::Punct(p) => Some(p.as_char().to_string()),
            TokenTree::Literal(_) => None,
        };
        last = [last[1].take(), last[2].take(), text];
    }
}

/// The `use` of a path of [`SHORT`].
fn import((leading, names): (bool, &[&str])) -> syn::Item {
    let ident = |name: &str| Ident::new(name, Span::call_site());
    let (last, init) = names.split_last().unwrap_or((&"", &[]));
    let tree = init.iter().rev().fold(syn::UseTree::Name(syn::UseName { ident: ident(last) }), |tree, name| {
        syn::UseTree::Path(syn::UsePath {
            ident: ident(name),
            colon2_token: syn::token::PathSep::default(),
            tree: Box::new(tree),
        })
    });
    syn::Item::Use(syn::ItemUse {
        attrs: vec![],
        vis: syn::Visibility::Inherited,
        use_token: syn::token::Use::default(),
        leading_colon: leading.then(syn::token::PathSep::default),
        tree,
        semi_token: syn::token::Semi::default(),
    })
}

/// Returns `tokens` with each path of [`SHORT`] that is not `whole` as its last name, as [`ShortPaths`] does in a
/// syntax tree, and `__private::x` as `x` when [`Private::shortens`] says so. Sets `used` for each one it shortens.
fn short_paths(
    tokens: TokenStream,
    whole: [bool; SHORT.len()],
    used: &mut [bool; SHORT.len()],
    private: &mut Private<'_>,
) -> TokenStream {
    use proc_macro2::{Group, TokenTree};
    let mut out: Vec<TokenTree> = vec![];
    for tt in tokens {
        let tt = match tt {
            TokenTree::Group(g) => {
                let mut ng = Group::new(g.delimiter(), short_paths(g.stream(), whole, used, private));
                ng.set_span(g.span());
                TokenTree::Group(ng)
            }
            TokenTree::Literal(l) if names_path(&out) => short_string_path(l, private),
            other @ (TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_)) => other,
        };
        out.push(tt);
        for (i, (leading, names)) in SHORT.iter().enumerate() {
            let mut words = vec![];
            for (at, name) in names.iter().enumerate() {
                if *leading || at > 0 {
                    words.extend([":", ":"]);
                }
                words.push(name);
            }
            let Some(start) = out.len().checked_sub(words.len()) else { continue };
            // A path that follows a name, as in `a::honig::__private`, or `::`, as in `super::super::super::client`,
            // does not start where it seems to.
            let inside = start.checked_sub(1).is_some_and(|at| match &out[at] {
                TokenTree::Ident(_) => true,
                TokenTree::Punct(p) => !leading && p.as_char() == ':',
                TokenTree::Group(_) | TokenTree::Literal(_) => false,
            });
            if !whole[i] && !inside && out[start..].iter().zip(&words).all(|(t, w)| t.to_string() == *w) {
                out.drain(start..out.len() - 1);
                used[i] = true;
                break;
            }
        }
        let keep = match out.as_slice() {
            [
                before @ ..,
                TokenTree::Ident(module),
                TokenTree::Punct(a),
                TokenTree::Punct(b),
                TokenTree::Ident(name),
            ] if *module == "__private"
                && a.as_char() == ':'
                && b.as_char() == ':'
                && starts_path(before)
                && private.shortens(&name.to_string()) =>
            {
                Some(before.len())
            }
            _ => None,
        };
        if let Some(keep) = keep {
            out.drain(keep..out.len() - 1);
        }
    }
    out.into_iter().collect()
}

/// The keys of a `serde` attribute whose string value is a path.
const SERDE_PATHS: [&str; 3] = ["deserialize_with", "serialize_with", "with"];

/// Whether the string after `before` is a path: the value of a key of [`SERDE_PATHS`].
fn names_path(before: &[TokenTree]) -> bool {
    matches!(before, [.., TokenTree::Ident(key), TokenTree::Punct(eq)] if eq.as_char() == '=' && SERDE_PATHS.iter().any(|k| key == k))
}

/// Returns the string `literal`, a path, with each `::honig::__private::x` in it as [`short_paths`] writes
/// `__private::x`.
fn short_string_path(literal: proc_macro2::Literal, private: &mut Private<'_>) -> TokenTree {
    let syn::Lit::Str(s) = syn::Lit::new(literal.clone()) else { return literal.into() };
    let value = s.value();
    let mut parts = value.split("::honig::__private::");
    let mut short = parts.next().unwrap_or_default().to_owned();
    for rest in parts {
        let name = rest.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or(rest);
        if !private.shortens(name) {
            short.push_str("__private::");
        }
        short.push_str(rest);
    }
    let mut out = proc_macro2::Literal::string(&short);
    out.set_span(literal.span());
    out.into()
}

/// Whether a path starts after `before`: not after a name or `::`, as in `a::__private`. A lone `:`, as in
/// `field: __private::x`, ends what comes before.
pub(super) fn starts_path(before: &[TokenTree]) -> bool {
    match before {
        [.., TokenTree::Ident(_)] => false,
        [.., TokenTree::Punct(a), TokenTree::Punct(b)] => {
            !(a.as_char() == ':' && a.spacing() == proc_macro2::Spacing::Joint && b.as_char() == ':')
        }
        _ => true,
    }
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

/// A number whose parts all have fewer digits stays as it is (`clippy::inconsistent_digit_grouping`).
const GROUPED_FROM: usize = 5;
/// Digits per group: thousands.
const GROUP: usize = 3;

/// Returns the digits of a decimal number in groups of three. The integer part goes from the point leftwards. The
/// fraction goes from the point rightwards. The sign and the exponent stay as they are.
fn grouped(number: &str) -> String {
    let (sign, unsigned) = number.split_at(usize::from(number.starts_with('-')));
    let (mantissa, exponent) = unsigned.split_at(unsigned.find(['e', 'E']).unwrap_or(unsigned.len()));
    let (int, fraction) = mantissa.split_once('.').map_or((mantissa, None), |(i, f)| (i, Some(f)));
    let grouped = int.len().max(fraction.map_or(0, str::len)) >= GROUPED_FROM;
    let threes = |digits: &str, head| if grouped { in_threes(digits, head) } else { digits.to_owned() };
    let fraction = fraction.map(|f| format!(".{}", threes(f, 0))).unwrap_or_default();
    format!("{sign}{}{fraction}{exponent}", threes(int, int.len() % GROUP))
}

/// Returns `digits` as a first group of `head` digits (none when 0) and then groups of three joined by `_`.
fn in_threes(digits: &str, head: usize) -> String {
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
        assert_eq!(grouped("9999999.9999"), "9_999_999.999_9");
        assert_eq!(grouped("1234.12345"), "1_234.123_45");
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

    /// Returns `tokens` printed as a library file, without spaces.
    fn squashed(tokens: proc_macro2::TokenStream) -> String {
        print("a.rs", tokens, false).unwrap().split_whitespace().collect()
    }

    /// Only a path that goes past `::honig::__private` names an item of it.
    #[test]
    fn a_bare_private_path_stays() {
        assert_eq!(
            squashed(quote::quote!(
                type A = ::honig::__private;
            )),
            "typeA=::honig::__private;"
        );
        assert_eq!(
            squashed(quote::quote!(
                type A = __private;
            )),
            "typeA=__private;"
        );
    }

    /// The items of `__private` in a trait are imported too.
    #[test]
    fn a_private_path_in_a_trait_is_short() {
        let printed = squashed(quote::quote!(
            trait T {
                fn f() -> ::honig::__private::Value;
            }
        ));
        assert_eq!(printed, "use::honig::__private::Value;traitT{fnf()->Value;}");
    }

    /// A module that defines or imports the name of a path of its parent keeps the path whole.
    #[test]
    fn a_name_of_the_module_keeps_a_parent_path_whole() {
        let order = quote::quote!(
            fn f() {
                let _ = super::super::client::Order;
            }
        );
        assert!(
            squashed(quote::quote!(mod m { #order })).contains("use super::super::client;".replace(' ', "").as_str())
        );
        for own in [
            quote::quote!(
                fn client() {}
            ),
            quote::quote!(
                use crate::x::client;
            ),
        ] {
            let printed = squashed(quote::quote!(mod m { #own #order }));
            assert!(printed.contains("super::super::client::Order"), "{printed}");
        }
    }

    /// A name that the file uses at the start of a path, in a macro or in a trait keeps `__private::` on an item of
    /// that name. The later names of a path take no name.
    #[test]
    fn a_name_of_the_file_keeps_a_private_path_whole() {
        let value = quote::quote!(
            fn g() -> ::honig::__private::Value {
                todo!()
            }
        );
        for taken in [
            quote::quote!(
                fn f() {
                    Value::new();
                }
            ),
            quote::quote!(
                fn f() {
                    m!(Value);
                }
            ),
            quote::quote!(
                trait T {
                    fn f(v: Value);
                }
            ),
        ] {
            let printed = squashed(quote::quote!(#taken #value));
            assert!(printed.contains("->__private::Value"), "{printed}");
        }
        let printed = squashed(quote::quote!(fn f() { a::Value::new(); } #value));
        assert!(printed.contains("->Value"), "{printed}");
    }

    /// A generic parameter of an item of an impl or a trait keeps `__private::` on an item of its name.
    #[test]
    fn a_generic_of_an_impl_or_trait_item_keeps_a_private_path_whole() {
        for item in [
            quote::quote!(impl A { fn f<Value>(v: Value) -> ::honig::__private::Value { todo!() } }),
            quote::quote!(
                trait T {
                    fn f<Value>(v: Value) -> ::honig::__private::Value;
                }
            ),
        ] {
            let printed = squashed(item);
            assert!(printed.contains("->__private::Value"), "{printed}");
        }
    }

    /// A generic parameter of an item of an impl or a trait is no name of the file: another item shortens a path to an
    /// item of `__private` of its name.
    #[test]
    fn a_generic_of_an_impl_or_trait_item_leaves_other_items_short() {
        let value = quote::quote!(
            fn g() -> ::honig::__private::Value {
                todo!()
            }
        );
        for item in [
            quote::quote!(impl A { fn f<Value>(v: Value) {} }),
            quote::quote!(
                trait T {
                    fn f<Value>(v: Value);
                }
            ),
        ] {
            let printed = squashed(quote::quote!(#item #value));
            assert!(printed.contains("->Value"), "{printed}");
        }
    }

    /// A path of a parent module in a macro is short too, but after a `::` that makes it part of a longer path.
    #[test]
    fn a_parent_path_in_a_macro_is_short() {
        let printed = squashed(quote::quote!(
            mod m {
                fn f() {
                    m!(&super::super::client::Order);
                }
            }
        ));
        assert!(printed.contains("m!(&client::Order)"), "{printed}");
        let printed = squashed(quote::quote!(
            mod m {
                fn f() {
                    m!(super::super::super::client::Order);
                }
            }
        ));
        assert!(printed.contains("m!(super::super::super::client::Order)"), "{printed}");
    }

    /// A path starts after `:` alone, not after a name or `::`.
    #[test]
    fn a_path_starts_after_a_lone_colon() {
        use proc_macro2::{Ident, Punct, Spacing, Span, TokenTree};
        let colon = |spacing| TokenTree::Punct(Punct::new(':', spacing));
        assert!(super::starts_path(&[]));
        assert!(super::starts_path(&[colon(Spacing::Alone), colon(Spacing::Alone)]));
        assert!(!super::starts_path(&[colon(Spacing::Joint), colon(Spacing::Alone)]));
        assert!(!super::starts_path(&[TokenTree::Ident(Ident::new("a", Span::call_site()))]));
    }

    /// In a binary every bare `pub` is `pub(crate)`, in macros too. A restricted one stays.
    #[test]
    fn a_binary_makes_pub_crate_only() {
        let printed: String = print("a.rs", quote::quote!(m! { pub struct A { pub x: u8, pub(super) y: u8 } }), true)
            .unwrap()
            .split_whitespace()
            .collect();
        assert!(printed.contains("pub(crate)structA{pub(crate)x:u8,pub(super)y:u8}"), "{printed}");
    }

    /// The digits of numbers in macros and attributes are grouped too.
    #[test]
    fn numbers_in_macros_and_attributes_are_grouped() {
        let printed = squashed(quote::quote!(
            #[a(1234567)]
            fn f() {
                m!(1234567);
            }
        ));
        assert_eq!(printed.matches("1_234_567").count(), 2, "{printed}");
    }

    /// A type refers to itself as `Self` in its own enum and inherent impls, not in a trait impl.
    #[test]
    fn a_type_is_self_only_in_its_own_items() {
        let printed = squashed(quote::quote! {
            enum Tree { Node(Box<Tree>) }
            impl Clone for Tree { fn clone(&self) -> Tree { todo!() } }
        });
        assert!(printed.contains("Node(Box<Self>)"), "{printed}");
        assert!(printed.contains("fnclone(&self)->Tree"), "{printed}");
    }
}
