//! Generated code passes each choice to the runtime as a named value: `Presence::Required`, never `true`.
//! A computed condition (`record_unless(ok)`) is no literal and passes.

use syn::visit::{self, Visit};

/// The calls into `__private` with a literal bool among their arguments.
#[derive(Default)]
struct BareBools {
    /// The names that the file imports from `__private`.
    imported: Vec<String>,
    found: Vec<String>,
}

impl BareBools {
    /// Is `path` a function of `__private`? A tuple struct such as `Explode(true)` names its value.
    fn is_private_fn(&self, path: &syn::Path) -> bool {
        let Some(last) = path.segments.last() else { return false };
        let name = last.ident.to_string();
        !name.starts_with(char::is_uppercase)
            && (path.segments.iter().any(|s| s.ident == "__private") || self.imported.contains(&name))
    }
}

/// Is a literal `true` or `false` in `e`, directly or in a tuple, an array or a reference? A nested call is checked
/// on its own.
fn has_bare_bool(e: &syn::Expr) -> bool {
    if let syn::Expr::Tuple(t) = e {
        return t.elems.iter().any(has_bare_bool);
    }
    if let syn::Expr::Array(a) = e {
        return a.elems.iter().any(has_bare_bool);
    }
    if let syn::Expr::Reference(r) = e {
        return has_bare_bool(&r.expr);
    }
    matches!(e, syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(_), .. }))
}

/// Collects the names of `use ::honig::__private::{..}`.
fn private_names(tree: &syn::UseTree, inside: bool, names: &mut Vec<String>) {
    match tree {
        syn::UseTree::Path(p) => private_names(&p.tree, inside || p.ident == "__private", names),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| private_names(t, inside, names)),
        syn::UseTree::Name(n) if inside => names.push(n.ident.to_string()),
        syn::UseTree::Rename(r) if inside => names.push(r.rename.to_string()),
        syn::UseTree::Name(_) | syn::UseTree::Rename(_) | syn::UseTree::Glob(_) => {}
    }
}

impl<'ast> Visit<'ast> for BareBools {
    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        private_names(&u.tree, false, &mut self.imported);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = &*call.func
            && self.is_private_fn(&p.path)
            && call.args.iter().any(has_bare_bool)
        {
            self.found.push(quote::ToTokens::to_token_stream(call).to_string());
        }
        visit::visit_expr_call(self, call);
    }
}

#[test]
fn generated_code_names_each_choice_it_passes_to_the_runtime() {
    let found = super::support::generated_sources();
    let mut bare = vec![];
    for (file, text) in &found {
        let mut bools = BareBools::default();
        bools.visit_file(&syn::parse_file(text).unwrap());
        bare.extend(bools.found.into_iter().map(|c| format!("{file}: {c}")));
    }
    assert!(!found.is_empty(), "no generated file found");
    assert!(bare.is_empty(), "{} calls pass a bare bool to the runtime:\n{}", bare.len(), bare.join("\n"));
}
