//! No `?` inside the arguments of a call that has a `?` of its own on the same line, and no tuple of two `?` on one
//! line. `print(&list()?)?` hides which of the two calls failed: each gets its own line. A chain such as
//! `o.get("url")?.as_str()?` stays on one line.

use syn::punctuated::Punctuated;
use syn::visit::Visit;

use super::support::{root, sources};

/// The arguments of a macro that takes expressions, such as `writeln!`. None for one that does not, such as `quote!`.
fn macro_args(mac: &syn::Macro) -> Option<Punctuated<syn::Expr, syn::Token![,]>> {
    mac.parse_body_with(Punctuated::parse_terminated).ok()
}

/// The line of each `?` in an expression. A closure returns its own `?`, so its body is skipped.
#[derive(Default)]
struct Marks(Vec<usize>);

impl<'ast> Visit<'ast> for Marks {
    fn visit_expr_try(&mut self, expr: &'ast syn::ExprTry) {
        self.0.push(expr.question_token.span.start().line);
        syn::visit::visit_expr_try(self, expr);
    }

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        macro_args(mac).iter().flatten().for_each(|arg| self.visit_expr(arg));
    }
}

/// The lines of each `?` in the arguments of the call that `expr` makes, `.await`ed or not.
fn argument_marks(expr: &syn::Expr) -> Vec<usize> {
    let mut marks = Marks::default();
    if let syn::Expr::Await(awaited) = expr {
        return argument_marks(&awaited.base);
    }
    if let syn::Expr::Call(call) = expr {
        call.args.iter().for_each(|arg| marks.visit_expr(arg));
    }
    if let syn::Expr::MethodCall(call) = expr {
        call.args.iter().for_each(|arg| marks.visit_expr(arg));
    }
    if let syn::Expr::Macro(mac) = expr {
        macro_args(&mac.mac).iter().flatten().for_each(|arg| marks.visit_expr(arg));
    }
    marks.0
}

/// The lines with a `?` nested in a call that has its own, or with a tuple of two `?`.
#[derive(Default)]
struct Found(Vec<usize>);

impl<'ast> Visit<'ast> for Found {
    fn visit_expr_try(&mut self, expr: &'ast syn::ExprTry) {
        let line = expr.question_token.span.start().line;
        if argument_marks(&expr.expr).contains(&line) {
            self.0.push(line);
        }
        syn::visit::visit_expr_try(self, expr);
    }

    fn visit_expr_tuple(&mut self, tuple: &'ast syn::ExprTuple) {
        let mut lines: Vec<usize> = (tuple.elems.iter())
            .filter_map(|e| if let syn::Expr::Try(t) = e { Some(t.question_token.span.start().line) } else { None })
            .collect();
        lines.sort_unstable();
        self.0.extend(lines.windows(2).filter(|w| w.first() == w.get(1)).filter_map(|w| w.first().copied()));
        syn::visit::visit_expr_tuple(self, tuple);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        macro_args(mac).iter().flatten().for_each(|arg| self.visit_expr(arg));
    }
}

/// The lines of `source` with a nested `?`.
fn nested(source: &str) -> Vec<usize> {
    let mut found = Found::default();
    found.visit_file(&syn::parse_file(source).unwrap());
    found.0.sort_unstable();
    found.0.dedup();
    found.0
}

#[test]
fn no_question_mark_is_nested_in_a_call_with_its_own() {
    let mut files = super::support::all_sources();
    for dir in ["examples/shop/src", "tests/e2e/src", "docs/playground/src"] {
        sources(&root().join(dir), &mut files);
    }
    let found: Vec<String> = files
        .iter()
        .flat_map(|(file, source)| nested(source).into_iter().map(move |line| format!("{file}:{line}")))
        .collect();
    assert!(found.is_empty(), "a `?` in the arguments of a call with a `?` of its own:\n{}", found.join("\n"));
}

#[test]
fn a_nested_question_mark_is_found_and_a_chain_is_not() {
    let source = "fn a() {
    let b = c(d()?)?;
    writeln!(out, \"{}\", e()?)?;
    let f = (g()?, h()?);
    let i = j.get(\"k\")?.as_str()?;
    let l = m(n()?);
    let o = Some(p.next()?.q()?);
    let r = s.and_then(|t| t.get(\"u\")?.as_str())?;
    let v = w(x()?).await?;
}
";
    assert_eq!(nested(source), [2, 3, 4, 9]);
}
