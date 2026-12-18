//! The scope and credential enums and the credential checks of a server.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::quote;

use crate::asyncapi::ws::Socket;
use crate::emit::rust::http::security::scope_enum;
use crate::emit::rust::http::shared::boxing;
use crate::emit::rust::names::pascal;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, ident, lit};
use crate::ir::Api;
use crate::ir::http::Operation;
use crate::ir::http::declared as requirements;
use crate::ir::names::Name;
use crate::ir::security::{SchemeKind, SecurityScheme as Scheme};
use crate::requirement::Requirement;

/// Returns the requirements of `ops`, and with `sockets` those of the WebSocket handshakes, which the same `Api`
/// checks.
pub(crate) fn requirements_of<'a>(api: &'a Api, ops: &[&'a Operation], sockets: bool) -> Vec<&'a Requirement> {
    let handshakes = api.messaging.sockets.iter().filter(|_| sockets).flat_map(|s| &s.security).flatten();
    requirements(ops.iter().copied()).chain(handshakes).collect()
}

/// Returns the schemes that the requirements `reqs` list, each once in the order of the description, with their
/// `Credential` variant.
pub(crate) fn used_schemes<'a>(api: &'a Api, reqs: &[&Requirement]) -> Vec<(&'a Scheme, String)> {
    let used: BTreeSet<&str> = reqs.iter().map(|r| r.scheme.as_str()).collect();
    api.schemes.iter().zip(credential_variants(api)).filter(|(s, _)| used.contains(s.name.as_str())).collect()
}

/// Returns the name of the method that checks a credential of the scheme whose `Credential` variant is `variant`:
/// `verify_pat`.
pub(crate) fn verify_name(variant: &str) -> proc_macro2::Ident {
    ident(&format!("verify_{}", crate::emit::rust::names::snake(&Name::new(variant))))
}

/// Returns one method per scheme that `reqs` list: it checks the credential and returns who sent the request, or `None`
/// for a credential that is not valid. A scheme with scopes or roles returns the scopes that the credential grants too.
/// With `allow_unimplemented` each has a default that refuses every credential.
pub(crate) fn verify_methods(api: &Api, reqs: &[&Requirement], allow_unimplemented: bool) -> TokenStream {
    let methods = used_schemes(api, reqs).into_iter().map(|(scheme, variant)| {
        let name = verify_name(&variant);
        let own = ident(&variant);
        let found = match scope_enum(api, scheme) {
            None => quote!(Self::#own),
            Some(scope) => quote!(::honig::Granted<Self::#own, #scope>),
        };
        let (arg, unused) = match scheme.kind {
            SchemeKind::Basic => (quote!(login: ::honig::Basic<'_>,), quote!(login)),
            SchemeKind::MutualTls => (quote!(), quote!(())),
            SchemeKind::ApiKey { .. } | SchemeKind::Bearer | SchemeKind::OtherHttp(_) => {
                (quote!(credential: &str,), quote!(credential))
            }
        };
        let body = if allow_unimplemented {
            quote!({
                _ = (#unused, request);
                std::future::ready(Ok(None))
            })
        } else {
            quote!(;)
        };
        quote! {
            fn #name(&self, #arg request: &::honig::Request)
                -> impl Future<Output = Result<Option<#found>, ApiError>> + Send #body
        }
    });
    quote!(#(#methods)*)
}

/// Returns what the server of `reqs` carries from the check of a credential to the operation: `values<A>`
/// (`SchemeValue<A>`), or `()` when `reqs` list no scheme.
pub(crate) fn value_type(api: &Api, reqs: &[&Requirement], values: &str) -> TokenStream {
    let values = ident(values);
    if used_schemes(api, reqs).is_empty() { quote!(()) } else { quote!(#values<A>) }
}

/// Returns, for `operations`, the trait `tr` with one associated type per scheme that `reqs` list, and the enum
/// `values` of them. `None` when `reqs` list no scheme.
pub(crate) fn scheme_trait(api: &Api, reqs: &[&Requirement], tr: &str, values: &str) -> Option<TokenStream> {
    let value = scheme_value_enum(api, reqs, values, tr)?;
    let (tr, types) = (ident(tr), scheme_types(api, reqs));
    Some(quote! {
        #[doc(hidden)]
        pub trait #tr {
            #types
        }

        #value
    })
}

/// Returns the impl of `tr`, the trait of `operations` that [`scheme_trait`] returns, for each `Api`, and the import
/// of `values`, its enum, as `SchemeValue`. `None` when `reqs` list no scheme.
pub(crate) fn scheme_impl(
    api: &Api,
    reqs: &[&Requirement],
    tr: &TokenStream,
    values: &TokenStream,
) -> Option<TokenStream> {
    let used = used_schemes(api, reqs);
    if used.is_empty() {
        return None;
    }
    let types = used.iter().map(|(_, v)| {
        let name = ident(v);
        quote!(type #name = <A as Api>::#name;)
    });
    Some(quote! {
        use #values as SchemeValue;

        impl<A: Api> #tr for A {
            #(#types)*
        }
    })
}

/// Returns one associated type per scheme that `reqs` list: what its `verify_` method finds.
pub(crate) fn scheme_types(api: &Api, reqs: &[&Requirement]) -> TokenStream {
    let types = used_schemes(api, reqs).into_iter().map(|(_, variant)| {
        let name = ident(&variant);
        quote!(type #name: Clone + Send + Sync + 'static;)
    });
    quote!(#(#types)*)
}

/// Returns `name<A: tr>`: one variant per scheme that `reqs` list with what its `verify_` method found, and a method
/// per scheme that returns its value. The server carries it from the check of a credential to the operation, which
/// gets its own `Security` of it. `None` when `reqs` list no scheme.
pub(crate) fn scheme_value_enum(api: &Api, reqs: &[&Requirement], name: &str, tr: &str) -> Option<TokenStream> {
    let used = used_schemes(api, reqs);
    if used.is_empty() {
        return None;
    }
    let (name, tr) = (ident(name), ident(tr));
    let several = used.len() > 1;
    let variants: Vec<_> = used.iter().map(|(_, v)| ident(v)).collect();
    let labels = used.iter().map(|(_, v)| v.as_str());
    let getters = used.iter().map(|(_, v)| {
        let (variant, getter) = (ident(v), crate::emit::rust::syntax::snake_ident(&Name::new(v)));
        let others: Vec<_> = variants.iter().filter(|o| **o != variant).collect();
        let other = several.then(|| quote!(#(Self::#others(_))|* => None,));
        quote! {
            #[must_use]
            pub fn #getter(self) -> Option<A::#variant> {
                match self { Self::#variant(v) => Some(v), #other }
            }
        }
    });
    Some(quote! {
        pub enum #name<A: #tr> {
            #(#variants(A::#variants),)*
        }

        impl<A: #tr> Clone for #name<A> {
            fn clone(&self) -> Self {
                match self { #(Self::#variants(v) => Self::#variants(v.clone()),)* }
            }
        }

        // The variant only: a value is a credential.
        impl<A: #tr> std::fmt::Debug for #name<A> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self { #(Self::#variants(..) => #labels,)* })
            }
        }

        impl<A: #tr> #name<A> {
            #(#getters)*
        }
    })
}

/// Returns the variant of the `Security` of `security` for each of its alternatives: the names of its schemes
/// joined by `And`, `Anonymous` for an empty one. Two alternatives of the same schemes share one.
fn security_variants(api: &Api, security: &[Vec<Requirement>]) -> Vec<(String, Vec<String>)> {
    let names: Vec<(&str, String)> =
        api.schemes.iter().map(|s| s.name.as_str()).zip(credential_variants(api)).collect();
    security
        .iter()
        .map(|alt| {
            let schemes: Vec<String> =
                alt.iter().filter_map(|r| names.iter().find(|(n, _)| *n == r.scheme).map(|(_, v)| v.clone())).collect();
            let variant = if schemes.is_empty() { "Anonymous".to_owned() } else { schemes.join("And") };
            (variant, schemes)
        })
        .collect()
}

/// Returns the scheme of `security` when it has one alternative of one scheme, by its variant: the handler then
/// gets the value of that scheme itself, as no other alternative can pass.
fn single_scheme(api: &Api, security: &[Vec<Requirement>]) -> Option<String> {
    let mut variants = security_variants(api, security);
    variants.dedup_by(|a, b| a.0 == b.0);
    match variants.as_mut_slice() {
        [(_, schemes)] if schemes.len() == 1 => schemes.pop(),
        _ => None,
    }
}

/// Returns the variant and schemes of `security` when it has one alternative of several schemes: its `Security` is a
/// struct with a field per scheme, as no other alternative can pass.
fn single_alternative(api: &Api, security: &[Vec<Requirement>]) -> Option<(String, Vec<String>)> {
    let mut variants = security_variants(api, security);
    variants.dedup_by(|a, b| a.0 == b.0);
    match variants.as_mut_slice() {
        [(variant, schemes)] if schemes.len() > 1 => Some((std::mem::take(variant), std::mem::take(schemes))),
        _ => None,
    }
}

/// Returns the fields of a `Security` that store the values of `schemes`, by their `Credential` variants.
fn scheme_fields(schemes: &[String]) -> Vec<proc_macro2::Ident> {
    schemes.iter().map(|s| crate::emit::rust::syntax::snake_ident(&Name::new(s))).collect()
}

/// Returns the trait in `operations` with the scheme types of the trait that `op` is a method of: `Schemes` for a
/// path operation, `WebhookSchemes` for a webhook or callback. The server implements it for each `Api`, so that
/// `operations` never refers to the server.
fn trait_of(op: &Operation) -> TokenStream {
    if crate::emit::rust::http::shared::is_path(op) { quote!(Schemes) } else { quote!(WebhookSchemes) }
}

/// Returns the enum in `operations` of what the `verify_` methods of the trait of `op` found, as [`trait_of`] picks it.
pub(crate) fn value_of(op: &Operation) -> TokenStream {
    if crate::emit::rust::http::shared::is_path(op) { quote!(SchemeValue) } else { quote!(WebhookSchemeValue) }
}

/// Returns the `Security` of `op`: one variant per alternative of its `security` with what the `verify_` method of
/// each of its schemes found, a field per scheme when an alternative has several. `None` for an operation without
/// `security`.
pub(crate) fn security_enum(api: &Api, op: &Operation) -> Option<TokenStream> {
    security_type(api, &op.security, &trait_of(op))
}

/// Returns the `Security` of the requirements `security`, whose schemes are the types of the trait `tr` of
/// `operations`. `None` when it asks for nothing.
pub(crate) fn security_type(api: &Api, security: &[Vec<Requirement>], tr: &TokenStream) -> Option<TokenStream> {
    if security.is_empty() {
        return None;
    }
    if let Some(scheme) = single_scheme(api, security) {
        let scheme = ident(&scheme);
        return Some(quote!(pub type Security<A> = <A as super::#tr>::#scheme;));
    }
    if let Some((variant, schemes)) = single_alternative(api, security) {
        let fields = scheme_fields(&schemes);
        let types = schemes.iter().map(|s| ident(s));
        // A derive would demand `A: Clone`, the whole `Api`: each value is `Clone` already.
        return Some(quote! {
            pub struct Security<A: super::#tr> {
                #(pub #fields: A::#types,)*
            }

            impl<A: super::#tr> Clone for Security<A> {
                fn clone(&self) -> Self {
                    Self { #(#fields: self.#fields.clone(),)* }
                }
            }

            // The schemes only: a value is a credential.
            impl<A: super::#tr> std::fmt::Debug for Security<A> {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str(#variant)
                }
            }
        });
    }
    let mut seen: Vec<String> = Vec::new();
    let (mut clones, mut names) = (vec![], vec![]);
    let variants: Vec<TokenStream> = (security_variants(api, security).into_iter())
        .filter_map(|(variant, schemes)| {
            if seen.contains(&variant) {
                return None;
            }
            seen.push(variant.clone());
            let v = ident(&variant);
            match schemes.as_slice() {
                [] => {
                    clones.push(quote!(Self::#v => Self::#v,));
                    names.push(quote!(Self::#v => #variant,));
                    Some(quote!(#v,))
                }
                [scheme] => {
                    clones.push(quote!(Self::#v(v0) => Self::#v(v0.clone()),));
                    names.push(quote!(Self::#v(..) => #variant,));
                    let t = ident(scheme);
                    Some(quote!(#v(A::#t),))
                }
                _ => {
                    let fields = scheme_fields(&schemes);
                    let types = schemes.iter().map(|s| ident(s));
                    clones.push(quote!(Self::#v { #(#fields),* } => Self::#v { #(#fields: #fields.clone()),* },));
                    names.push(quote!(Self::#v { .. } => #variant,));
                    Some(quote!(#v { #(#fields: A::#types),* },))
                }
            }
        })
        .collect();
    // A derive would demand `A: Clone`, the whole `Api`: each value is `Clone` already.
    Some(quote! {
        pub enum Security<A: super::#tr> {
            #(#variants)*
        }

        impl<A: super::#tr> Clone for Security<A> {
            fn clone(&self) -> Self {
                match self { #(#clones)* }
            }
        }

        // The variant only: a value is a credential.
        impl<A: super::#tr> std::fmt::Debug for Security<A> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self { #(#names)* })
            }
        }
    })
}

/// Returns `security` of `op` for its module: who sent a request, its `Security`, from what the server verified.
/// `None` is 401.
pub(crate) fn security_of(api: &Api, op: &Operation) -> TokenStream {
    security_fn(api, &op.security, &trait_of(op), &value_of(op))
}

/// Returns `security` of the requirements `security` for the module that has its `Security`: the trait `tr` and enum
/// `value` of `operations` name what the `verify_` methods found.
pub(crate) fn security_fn(
    api: &Api,
    security: &[Vec<Requirement>],
    tr: &TokenStream,
    value: &TokenStream,
) -> TokenStream {
    let m = quote!(self);
    let variants = security_variants(api, security);
    let single = single_scheme(api, security).is_some();
    let one_alternative = single_alternative(api, security).is_some();
    let anonymous = variants.iter().any(|(_, s)| s.is_empty());
    // Alternatives of the same schemes (with other scopes) make the same variant: one arm.
    let mut arms: Vec<(Vec<usize>, &String, &Vec<String>)> = Vec::new();
    for (i, (variant, schemes)) in variants.iter().enumerate().filter(|(_, (_, s))| !s.is_empty()) {
        match arms.iter_mut().find(|(_, v, _)| *v == variant) {
            Some((indices, ..)) => indices.push(i),
            None => arms.push((vec![i], variant, schemes)),
        }
    }
    let arms = arms.into_iter().map(|(indices, variant, schemes)| {
        let v = ident(variant);
        let consecutive = indices.windows(2).all(|w| w[1] == w[0] + 1);
        let fields = scheme_fields(schemes);
        let getters: Vec<_> = fields.iter().map(|g| quote!(values.next()?.#g()?)).collect();
        // Consecutive alternatives are one range: clippy reports `0 | 1 | 2`.
        let indices: Vec<_> = indices.into_iter().map(proc_macro2::Literal::usize_unsuffixed).collect();
        let at = match indices.as_slice() {
            [first, .., last] if consecutive => quote!(#first..=#last),
            _ => quote!(#(#indices)|*),
        };
        if single {
            return quote!(#at => Some(#(#getters),*),);
        }
        if one_alternative {
            return quote!(#at => Some(#m::Security { #(#fields: #getters),* }),);
        }
        if let [getter] = getters.as_slice() {
            return quote!(#at => Some(#m::Security::#v(#getter)),);
        }
        quote!(#at => Some(#m::Security::#v { #(#fields: #getters),* }),)
    });
    let take = if anonymous {
        quote!(let Some(passed) = passed else { return Some(#m::Security::Anonymous) };)
    } else {
        quote!(let passed = passed?;)
    };
    quote! {
        #[must_use]
        pub fn security<A: super::#tr>(
            passed: Option<::honig::SatisfiedSecurity<super::#value<A>>>,
        ) -> Option<Security<A>> {
            #take
            let mut values = passed.values.into_iter();
            match passed.alternative {
                #(#arms)*
                _ => None,
            }
        }
    }
}

/// Returns `::honig::__private::Operations::verify` of the server of `reqs`: the `verify_` method of the scheme of the credential,
/// on the `Api` that `api` reaches (`&*self.0`), its value a variant of `values` (`SchemeValue`).
pub(crate) fn verify_fn(api: &Api, reqs: &[&Requirement], reach: &TokenStream, values: &TokenStream) -> TokenStream {
    let value_type = if used_schemes(api, reqs).is_empty() { quote!(()) } else { quote!(#values<A>) };
    let signature = |names: TokenStream| {
        let verified = quote!(::honig::__private::Verdict<#value_type>);
        quote! {
            fn verify<'r>(
                &'r self,
                #names
            ) -> ::honig::__private::BoxFuture<'r, Result<#verified, ::honig::ApiError>>
        }
    };
    let used = used_schemes(api, reqs);
    if used.is_empty() {
        let signature = signature(quote!(_: &'static str, _: &'r str, _: &'r ::honig::Request));
        return quote!(#signature { Box::pin(std::future::ready(Ok(None))) });
    }
    let credential =
        if used.iter().all(|(s, _)| matches!(s.kind, SchemeKind::MutualTls)) { quote!(_) } else { quote!(credential) };
    let signature = signature(quote!(scheme: &'static str, #credential: &'r str, request: &'r ::honig::Request));
    let arms = used.into_iter().map(|(scheme, variant)| {
        let (key, name) = (lit(&scheme.name), verify_name(&variant));
        let call = match scheme.kind {
            SchemeKind::Basic => quote!(api.#name(::honig::Basic::of(credential), request).await?),
            SchemeKind::MutualTls => quote!(api.#name(request).await?),
            SchemeKind::ApiKey { .. } | SchemeKind::Bearer | SchemeKind::OtherHttp(_) => {
                quote!(api.#name(credential, request).await?)
            }
        };
        let v = ident(&variant);
        let verified = match scope_enum(api, scheme) {
            None => quote!(#call.map(|v| ::honig::Granted::from(#values::#v(v)))),
            Some(scope) => quote!(#call.map(|g| ::honig::Granted::new(
                #values::#v(g.value),
                g.scopes.into_iter().map(#scope::as_str).collect(),
            ))),
        };
        quote!(#key => Ok(#verified),)
    });
    quote! {
        #signature {
            let api = #reach;
            Box::pin(async move {
                match scheme {
                    #(#arms)*
                    _ => Ok(None),
                }
            })
        }
    }
}

/// Returns the variant name of each security scheme in `Credential`. Names are unique: a collision fails generation.
pub(crate) fn credential_variants(api: &Api) -> Vec<String> {
    api.schemes.iter().map(|s| pascal(&Name::new(&s.name))).collect()
}

/// Returns `Credential`: one variant per security scheme. So an authentication layer can match
/// exhaustively. A new scheme in the description is a compile error there.
pub(crate) fn credential_enum(api: &Api) -> Option<TokenStream> {
    if api.schemes.is_empty() {
        return None;
    }
    let names = credential_variants(api);
    // Only a scheme without a value, such as mutual TLS, borrows nothing from the request.
    let borrows = api.schemes.iter().any(|s| !matches!(s.kind, SchemeKind::MutualTls));
    let (lifetime, elided, value) =
        if borrows { (quote!(<'a>), quote!(<'_>), quote!(value)) } else { (quote!(), quote!(), quote!(_)) };
    let variants = api.schemes.iter().zip(&names).map(|(s, v)| {
        let v = ident(v);
        let doc = doc_opt(s.doc.as_deref());
        match s.kind {
            SchemeKind::Basic => quote! {
                #doc
                #v {
                    user: &'a str,
                    password: &'a str,
                },
            },
            SchemeKind::MutualTls => quote!(#doc #v,),
            SchemeKind::ApiKey { .. } | SchemeKind::Bearer | SchemeKind::OtherHttp(_) => quote!(#doc #v(&'a str),),
        }
    });
    let arms = api.schemes.iter().zip(&names).map(|(s, v)| {
        let v = ident(v);
        let name = lit(&s.name);
        match s.kind {
            SchemeKind::Basic => quote! {
                #name => {
                    let (user, password) = value.split_once(':').unwrap_or((value.as_str(), ""));
                    Some(Credential::#v { user, password })
                }
            },
            SchemeKind::MutualTls => quote!(#name => Some(Credential::#v),),
            SchemeKind::ApiKey { .. } | SchemeKind::Bearer | SchemeKind::OtherHttp(_) => {
                quote!(#name => Some(Credential::#v(value.as_str())),)
            }
        }
    });
    let shown = names.iter().zip(&api.schemes).map(|(v, s)| {
        let (text, v) = (lit(v), ident(v));
        match s.kind {
            SchemeKind::Basic => quote! {
                Self::#v { user, .. } => {
                    f.debug_struct(#text).field("user", user).field("password", &::honig::__private::HIDDEN).finish()
                }
            },
            SchemeKind::MutualTls => quote!(Self::#v => f.write_str(#text),),
            SchemeKind::ApiKey { .. } | SchemeKind::Bearer | SchemeKind::OtherHttp(_) => {
                quote!(Self::#v(_) => f.debug_tuple(#text).field(&::honig::__private::HIDDEN).finish(),)
            }
        }
    });
    Some(quote! {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub enum Credential #lifetime {
            #(#variants)*
        }

        impl std::fmt::Debug for Credential #elided {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self { #(#shown)* }
            }
        }

        #[must_use]
        pub fn credentials(request: &impl ::honig::Presents) -> Vec<Credential #elided> {
            request
                .credentials()
                .iter()
                .filter_map(|(scheme, #value)| match scheme.name() {
                    #(#arms)*
                    _ => None,
                })
                .collect()
        }
    })
}

/// Returns the items of the handshake module of `channel` that the server needs: the decoder of `Params`, the
/// sender, `Request` that its handshake method receives and, when it asks for `security`, its `Security`. `op` is the
/// `GET` of its handshake. `imports_types` says whether the module imports `types`.
pub(crate) fn handshake_items(
    api: &Api,
    space: &Space<'_>,
    channel: &Socket,
    op: &Operation,
    imports_types: bool,
) -> TokenStream {
    let nothing = super::params::takes_nothing(op);
    let params = if nothing { quote!(()) } else { quote!(Params) };
    let decode = (!nothing).then(|| {
        super::params::server_params(space, op, &quote!(self), &super::params::param_inputs(op), &boxing(space, op))
    });
    let sender_type = crate::emit::rust::asyncapi::ws::server::handshake_sender(channel, space, imports_types);
    let sender = sender_type.is_some().then(|| quote!(, Sender));
    let request = if channel.security.is_empty() {
        quote!(pub type Request = ::honig::HandlerRequest<#params, (), super::Operation #sender>;)
    } else {
        let (tr, value) = (quote!(Schemes), quote!(SchemeValue));
        let security = security_type(api, &channel.security, &tr);
        let of = security_fn(api, &channel.security, &tr, &value);
        quote! {
            #security
            #of
            pub type Request<A> = ::honig::HandlerRequest<#params, Security<A>, super::Operation #sender>;
        }
    };
    quote!(#decode #sender_type #request)
}

#[cfg(test)]
mod tests {
    /// The check of a scheme is `verify_` and the snake case of its variant.
    #[test]
    fn a_verify_method_is_named_after_its_variant() {
        assert_eq!(super::verify_name("Pat").to_string(), "verify_pat");
        assert_eq!(super::verify_name("ApiKey").to_string(), "verify_api_key");
    }
}
