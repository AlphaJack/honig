//! Credentials and `OAuth` flows on the client: setters and token, device and authorization-code methods.

use std::collections::BTreeSet;

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::emit::rust::http::shared::deprecated_scheme;
use crate::emit::rust::names::snake;
use crate::emit::rust::syntax::{doc_opt, lit, snake_ident};
use crate::ir::Api;
use crate::ir::names::Name;
use crate::ir::security::{SchemeKind, SecurityScheme};

/// Returns the setter of the credential of a scheme. It is `with_<scheme>` and unique among the methods of the client.
pub(crate) fn setter_name(api: &Api, scheme: &str) -> proc_macro2::Ident {
    let mut taken = BTreeSet::new();
    for s in &api.schemes {
        let name = snake(&crate::ir::names::unique(Name::new(&format!("with_{}", s.name)), &mut taken));
        if s.name == scheme {
            return format_ident!("{name}");
        }
    }
    format_ident!("with_{}", snake(&Name::new(scheme)))
}

/// Returns `WITH`: each scheme by name with the setter of `owner` that sets its credential, for the error that names
/// the setter to call.
pub(crate) fn setter_table(api: &Api, owner: &str) -> TokenStream {
    let rows = api.schemes.iter().filter(|s| s.kind != SchemeKind::MutualTls).map(|s| {
        let (n, f) = (lit(&s.name), lit(&format!("{owner}::{}", setter_name(api, &s.name))));
        quote!((#n, #f))
    });
    quote!(pub(super) const WITH: &[(&str, &str)] = &[#(#rows),*];)
}

/// Returns one typed setter per security scheme of a client that sends the operations of the enum `op`, each storing
/// into the map `map`. A misspelt scheme is a compile error. Basic auth splits the user and password apart.
pub(crate) fn credential_setters(api: &Api, op: &TokenStream, map: &TokenStream) -> Vec<TokenStream> {
    api.schemes
        .iter()
        .filter_map(|s| {
            let (f, n) = (setter_name(api, &s.name), lit(&s.name));
            let dep = deprecated_scheme(s.deprecated);
            // The certificate belongs to the transport (its TLS configuration).
            if s.kind == SchemeKind::MutualTls {
                return None;
            }
            let doc = doc_opt(s.doc.as_deref());
            Some(if s.kind == SchemeKind::Basic {
                quote! {
                    #doc
                    #dep
                    #[must_use]
                    pub fn #f(mut self, user: &str, password: &str) -> Self {
                        #map.insert(#n.to_owned(), Some(::honig::Credential::Value(format!("{user}:{password}"))));
                        self
                    }
                }
            } else if matches!(&s.kind, SchemeKind::ApiKey { location, .. } if location == "cookie") {
                // A browser, the cookie store of the HTTP client or a layer of the transport can send the cookie.
                let from_transport = format_ident!("{f}_from_transport");
                quote! {
                    #doc
                    #dep
                    #[must_use]
                    pub fn #f(mut self, value: impl Into<::honig::Credential<#op>>) -> Self {
                        #map.insert(#n.to_owned(), Some(value.into()));
                        self
                    }
                    /// The transport sends this cookie: the browser, the cookie store of the HTTP client or one of its
                    /// layers. The client sends no `Cookie` of its own, and the requirement counts as met.
                    #dep
                    #[must_use]
                    pub fn #from_transport(mut self) -> Self {
                        #map.insert(#n.to_owned(), None);
                        self
                    }
                }
            } else {
                quote! {
                    #doc
                    #dep
                    #[must_use]
                    pub fn #f(mut self, value: impl Into<::honig::Credential<#op>>) -> Self {
                        #map.insert(#n.to_owned(), Some(value.into()));
                        self
                    }
                }
            })
        })
        .collect()
}

/// Returns the `scopes` parameter of an `OAuth` helper of `s` and what it passes on: a slice of the scope enum of the
/// scheme, or no parameter for a scheme without scopes.
fn scopes(api: &Api, s: &SecurityScheme) -> (Option<TokenStream>, TokenStream) {
    match crate::emit::rust::http::security::scope_enum(api, s) {
        Some(e) => (Some(quote!(scopes: &[ops::#e],)), quote!(scopes.iter().copied().map(ops::#e::as_str))),
        None => (None, quote!([])),
    }
}

/// Returns the password grant function of a scheme whose token URL is `url`.
fn password_flow(dep: Option<&TokenStream>, sp: Option<&TokenStream>, sa: &TokenStream, url: &Literal) -> TokenStream {
    quote! {
        /// Fetches a token with the password grant. Pass its `access_token` to the setter of the scheme.
        #dep
        pub async fn exchange_password(
            client: &Client,
            app: &::honig::OAuthClient,
            username: &str,
            password: &str,
            #sp
        ) -> Result<::honig::Token, ::honig::ClientError> {
            ::honig::__private::exchange_password(
                &client.transport,
                #url,
                username,
                password,
                app,
                #sa
            )
            .await
        }
    }
}

/// Returns the functions of the authorization code flow: the page to send the user to and the code exchange.
fn code_flow(
    dep: Option<&TokenStream>,
    sp: Option<&TokenStream>,
    sa: &TokenStream,
    auth: &Literal,
    token_url: &Literal,
) -> TokenStream {
    quote! {
        /// Returns the page of the authorization code flow to send the user to. It sends nothing.
        #dep
        #[must_use]
        pub fn authorization_url(
            app: &::honig::OAuthClient,
            redirect_uri: &str,
            #sp
            state: &str,
            pkce: &::honig::Pkce,
        ) -> String {
            ::honig::__private::authorization_url(#auth, app, redirect_uri, #sa, state, pkce)
        }

        /// Exchanges the code that the user came back with for a token. Pass its `access_token` to the setter of
        /// the scheme.
        #dep
        pub async fn exchange_code(
            client: &Client,
            app: &::honig::OAuthClient,
            code: &str,
            redirect_uri: &str,
            pkce: &::honig::Pkce,
        ) -> Result<::honig::Token, ::honig::ClientError> {
            ::honig::__private::exchange_code(
                &client.transport,
                #token_url,
                code,
                redirect_uri,
                app,
                pkce,
            )
            .await
        }
    }
}

/// Returns the functions of the device flow: the start and the wait for the token.
fn device_flow(
    dep: Option<&TokenStream>,
    sp: Option<&TokenStream>,
    sa: &TokenStream,
    durl: &Literal,
    turl: &Literal,
) -> TokenStream {
    quote! {
        /// Starts the device flow: the code that the user enters elsewhere.
        #dep
        pub async fn exchange_device_code(
            client: &Client,
            app: &::honig::OAuthClient,
            #sp
        ) -> Result<::honig::DeviceCode, ::honig::ClientError> {
            ::honig::__private::exchange_device_code(&client.transport, #durl, app, #sa).await
        }

        /// Waits until the user entered the code and returns the token. It polls at the interval of the server and
        /// slower after each `slow_down`. Pass its `access_token` to the setter of the scheme.
        #dep
        pub async fn exchange_device_access_token(
            client: &Client,
            app: &::honig::OAuthClient,
            code: &::honig::DeviceCode,
        ) -> Result<::honig::Token, ::honig::ClientError> {
            ::honig::__private::exchange_device_access_token(&client.transport, #turl, app, code).await
        }
    }
}

/// Returns the flow functions of `s`, each a free function that returns what the server answered and changes no
/// client: authorization URLs, the token grants, refresh, the device flow and discovery. Empty for a scheme without
/// flows.
fn flows(api: &Api, s: &SecurityScheme) -> Vec<TokenStream> {
    let dep = deprecated_scheme(s.deprecated);
    let (sp, sa) = scopes(api, s);
    let mut out = vec![];
    if let Some(url) = &s.token_url {
        let url = lit(url);
        out.push(quote! {
            /// Fetches a token with the client credentials grant. Pass its `access_token` to the setter of the scheme.
            #dep
            pub async fn exchange_client_credentials(
                client: &Client,
                app: &::honig::OAuthClient,
                #sp
            ) -> Result<::honig::Token, ::honig::ClientError> {
                ::honig::__private::exchange_client_credentials(&client.transport, #url, app, #sa).await
            }
        });
    }
    if let Some(url) = &s.password_url {
        let url = lit(url);
        out.push(password_flow(dep.as_ref(), sp.as_ref(), &sa, &url));
    }
    if let Some((auth, token_url)) = &s.code {
        let (auth, token_url) = (lit(auth), lit(token_url));
        out.push(code_flow(dep.as_ref(), sp.as_ref(), &sa, &auth, &token_url));
    }
    if let Some(auth) = &s.implicit_url {
        let auth = lit(auth);
        out.push(quote! {
            /// Returns the page of the implicit flow to send the user to. It sends nothing.
            #dep
            #[must_use]
            pub fn implicit_url(app: &::honig::OAuthClient, redirect_uri: &str, #sp state: &str) -> String {
                ::honig::__private::implicit_url(#auth, app, redirect_uri, #sa, state)
            }
        });
    }
    if let Some((device_url, token_url)) = &s.device {
        let (durl, turl) = (lit(device_url), lit(token_url));
        out.push(device_flow(dep.as_ref(), sp.as_ref(), &sa, &durl, &turl));
    }
    let refreshes = s.code.is_some() || s.password_url.is_some() || s.device.is_some() || s.token_url.is_some();
    if let Some(url) = s.refresh_url.as_ref().filter(|_| refreshes) {
        let url = lit(url);
        out.push(quote! {
            /// Fetches a new token with `refresh_token`. Pass its `access_token` to the setter of the scheme.
            #dep
            pub async fn exchange_refresh_token(
                client: &Client,
                app: &::honig::OAuthClient,
                refresh_token: &str,
            ) -> Result<::honig::Token, ::honig::ClientError> {
                ::honig::__private::exchange_refresh_token(&client.transport, #url, refresh_token, app).await
            }

            /// Returns a source that sends `token` and renews it with its refresh token before it expires.
            ///
            /// Pass it to the setter of the scheme. A renewal without a refresh token fails with
            /// `ClientError::MissingCredentials`.
            #dep
            #[must_use]
            pub fn refreshing(
                client: &Client,
                app: ::honig::OAuthClient,
                token: ::honig::Token,
            ) -> ::honig::Refreshing {
                ::honig::__private::refreshing(client.transport.clone(), #url, app, token)
            }
        });
    }
    if let Some(url) = &s.discovery_url {
        let url = lit(url);
        out.push(quote! {
            /// Fetches the metadata of the authorization server.
            #dep
            pub async fn discover(client: &Client) -> Result<::honig::AuthMetadata, ::honig::ClientError> {
                ::honig::__private::discover(&client.transport, #url).await
            }
        });
    }
    out
}

/// Returns `pub mod oauth`: one module per `OAuth2` or `OpenID Connect` scheme with flows, named after the scheme.
/// `None` when no scheme declares a flow.
pub(crate) fn oauth_module(api: &Api) -> Option<TokenStream> {
    let schemes: Vec<TokenStream> = api
        .schemes
        .iter()
        .filter_map(|s| {
            let functions = flows(api, s);
            if functions.is_empty() {
                return None;
            }
            let module = snake_ident(&Name::new(&s.name));
            let doc = lit(&format!("The flows of the scheme `{}`.", s.name));
            // Every flow but discovery and refresh accepts scopes. Every flow but the URLs sends through a client.
            let scoped = s.token_url.is_some()
                || s.password_url.is_some()
                || s.code.is_some()
                || s.implicit_url.is_some()
                || s.device.is_some();
            let sends = s.token_url.is_some()
                || s.password_url.is_some()
                || s.code.is_some()
                || s.device.is_some()
                || s.discovery_url.is_some();
            let ops = crate::emit::rust::http::security::scope_enum(api, s).filter(|_| scoped).map(|_| {
                quote!(
                    use super::super::ops;
                )
            });
            let client = sends.then(|| {
                quote!(
                    use super::super::Client;
                )
            });
            Some(quote! {
                #[doc = #doc]
                pub mod #module {
                    #client
                    #ops

                    #(#functions)*
                }
            })
        })
        .collect();
    (!schemes.is_empty()).then(|| {
        quote! {
            /// The `OAuth2` flows of each scheme. Each function uses only the transport of the client and changes
            /// none of its credentials.
            pub mod oauth {
                #(#schemes)*
            }
        }
    })
}
