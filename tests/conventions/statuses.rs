//! Generated code names a status by its `StatusCode`, as the server side does: `StatusCode::OK`, never `200`.

use syn::visit::{self, Visit};

/// The comparisons and patterns of a status with a bare number.
#[derive(Default)]
struct BareStatuses(Vec<String>);

/// Is `lit` a number that could be a status code?
fn is_code(lit: &syn::Lit) -> bool {
    matches!(lit, syn::Lit::Int(i) if i.base10_parse::<u16>().is_ok_and(|n| (100..1000).contains(&n)))
}

/// Does `tokens` mention a status?
fn mentions_status(tokens: &impl quote::ToTokens) -> bool {
    tokens.to_token_stream().to_string().contains("status")
}

impl<'ast> Visit<'ast> for BareStatuses {
    fn visit_expr_binary(&mut self, b: &'ast syn::ExprBinary) {
        let literal = |e: &syn::Expr| matches!(e, syn::Expr::Lit(l) if is_code(&l.lit));
        if (literal(&b.left) || literal(&b.right)) && mentions_status(b) {
            self.0.push(quote::ToTokens::to_token_stream(b).to_string());
        }
        visit::visit_expr_binary(self, b);
    }

    fn visit_expr_match(&mut self, m: &'ast syn::ExprMatch) {
        if mentions_status(&m.expr) {
            for arm in &m.arms {
                if matches!(&arm.pat, syn::Pat::Lit(l) if is_code(&l.lit)) {
                    self.0.push(format!("{} => ..", quote::ToTokens::to_token_stream(&arm.pat)));
                }
            }
        }
        visit::visit_expr_match(self, m);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        // `matches!(status, 200 | 206)`.
        let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        else {
            return;
        };
        if m.path.is_ident("matches") && args.first().is_some_and(mentions_status) {
            let text = quote::ToTokens::to_token_stream(&m.tokens).to_string();
            if text.split(|c: char| !c.is_ascii_digit()).any(|w| w.len() == 3) {
                self.0.push(format!("matches!({text})"));
            }
        }
    }
}

#[test]
fn generated_code_names_each_status() {
    let found = super::support::generated_sources();
    let mut bare = vec![];
    for (file, text) in &found {
        let mut statuses = BareStatuses::default();
        statuses.visit_file(&syn::parse_file(text).unwrap());
        bare.extend(statuses.0.into_iter().map(|s| format!("{file}: {s}")));
    }
    assert!(!found.is_empty(), "no generated file found");
    assert!(bare.is_empty(), "{} statuses as a bare number:\n{}", bare.len(), bare.join("\n"));
}
