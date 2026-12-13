//! Builders that accept each value by name. Each required value is a type parameter that its setter moves from
//! `Unset` to `Set` (or `Checked`, when the value parses), and `build` exists only once every one is set.

use proc_macro2::{Delimiter, Ident, Literal, TokenStream, TokenTree};
use quote::{format_ident, quote};

use super::names::pascal;
use super::syntax::{builder_setter, lit, names_ident, snake_ident};
use crate::ir::names::Name;

/// One member of a builder: a field of a struct or a parameter of an operation.
pub(crate) struct Member {
    name: Ident,
    setter: Ident,
    state: String,
    ty: TokenStream,
    wire: Literal,
    deprecated: bool,
    slot: Slot,
}

/// How a member reaches the value that the builder builds.
enum Slot {
    /// A type parameter: `build` exists once it is set.
    Required,
    /// An `Option` field that stays `None` until it is set.
    Option,
    /// A field that is `start` until it is set; `nullable` wraps a set value in `Nullable::Value`.
    Optional { start: TokenStream, nullable: bool },
}

impl Member {
    /// Returns the required member `name` of type `ty`, which the wire spells `wire`.
    pub(crate) fn new(name: &Name, ty: TokenStream, wire: &str) -> Self {
        Self {
            name: snake_ident(name),
            setter: builder_setter(name),
            state: pascal(name),
            ty,
            wire: lit(wire),
            deprecated: false,
            slot: Slot::Required,
        }
    }

    /// Marks the setter of an optional member `#[deprecated]` when `deprecated`.
    pub(crate) const fn deprecated(mut self, deprecated: bool) -> Self {
        self.deprecated = deprecated;
        self
    }

    /// Makes the member optional: `None` until it is set.
    pub(crate) fn option(mut self) -> Self {
        self.slot = Slot::Option;
        self
    }

    /// Makes the member optional: `start` until it is set.
    pub(crate) fn optional(mut self, start: TokenStream) -> Self {
        self.slot = Slot::Optional { start, nullable: false };
        self
    }

    /// Makes the member optional and nullable: `Nullable::Absent` until it is set, `Nullable::Value` after.
    pub(crate) fn nullable(mut self) -> Self {
        self.slot = Slot::Optional { start: quote!(::honig::Nullable::Absent), nullable: true };
        self
    }

    const fn required(&self) -> bool {
        matches!(self.slot, Slot::Required)
    }

    /// Returns the field of the built value: the set value, or the start of the member when it was not set.
    fn finish(&self) -> TokenStream {
        let f = &self.name;
        match &self.slot {
            Slot::Required => quote!(::honig::__private::set_value(self.#f)),
            Slot::Option => quote!(self.#f),
            Slot::Optional { nullable: true, .. } => {
                quote!(self.#f.map_or(::honig::Nullable::Absent, ::honig::Nullable::Value))
            }
            Slot::Optional { start, .. } => unwrap_or(&quote!(self.#f), start),
        }
    }
}

/// Returns `option` unwrapped, or `start`: computed only when needed when it calls a function.
fn unwrap_or(option: &TokenStream, start: &TokenStream) -> TokenStream {
    let tokens: Vec<TokenTree> = start.clone().into_iter().collect();
    match tokens.split_last() {
        Some((TokenTree::Group(g), path)) if g.delimiter() == Delimiter::Parenthesis => {
            let path: TokenStream = path.iter().cloned().collect();
            if path.to_string() == "Default :: default" {
                quote!(#option.unwrap_or_default())
            } else if g.stream().is_empty() {
                quote!(#option.unwrap_or_else(#path))
            } else {
                quote!(#option.unwrap_or_else(|| #start))
            }
        }
        _ => quote!(#option.unwrap_or(#start)),
    }
}

/// A builder of `target`, named `name`.
pub(crate) struct Builder {
    /// The builder's type.
    pub(crate) name: Ident,
    /// The type that `build` fills in.
    pub(crate) target: TokenStream,
    /// The checked type that `build` converts the filled-in value into with `TryFrom`.
    pub(crate) outer: Option<TokenStream>,
    /// Do the setters accept `impl Into` and `build` return the value, as nothing can fail to parse?
    pub(crate) plain: bool,
    pub(crate) members: Vec<Member>,
    /// The fields that the builder sets itself, each ending in a comma: `kind: types::JarKind {},`.
    pub(crate) fixed: TokenStream,
}

impl Builder {
    /// Returns the builder type, its constructors, each setter and `build`.
    pub(crate) fn tokens(&self) -> TokenStream {
        let required: Vec<&Member> = self.members.iter().filter(|m| m.required()).collect();
        let states = self.states(&required);
        let name = &self.name;
        let (fields, tys): (Vec<&Ident>, Vec<&TokenStream>) = self.members.iter().map(|m| (&m.name, &m.ty)).unzip();
        let error = (!self.plain).then(|| quote!(__error: Option<::honig::BuildError>,));
        let error_start = (!self.plain).then(|| quote!(__error: None,));
        let error_move = (!self.plain).then(|| quote!(__error: self.__error,));
        let made = self.outer.as_ref().unwrap_or(&self.target);
        let generics = (!states.is_empty()).then(|| quote!(<#(#states),*>));
        let setters = required.iter().enumerate().map(|(i, m)| self.set_required(&states, i, m));
        let optional: Vec<&Member> = self.members.iter().filter(|m| !m.required()).collect();
        let options = self.options(generics.as_ref(), &optional);
        let build = self.build(&required);
        let retype = (!states.is_empty()).then(|| {
            let next: Vec<Ident> = states.iter().map(|s| format_ident!("{s}Next")).collect();
            quote! {
                impl #generics #name #generics {
                    fn with_state<#(#next),*>(self) -> #name<#(#next),*> {
                        #name { #(#fields: self.#fields,)* #error_move __state: ::core::marker::PhantomData }
                    }
                }
            }
        });
        quote! {
            #[derive(Debug)]
            #[must_use = "a builder does nothing until `build`"]
            pub struct #name<#(#states = ::honig::Unset),*> {
                #(#fields: Option<#tys>,)*
                #error
                __state: ::core::marker::PhantomData<(#(#states,)*)>,
            }

            impl #name {
                pub const fn new() -> Self {
                    Self { #(#fields: None,)* #error_start __state: ::core::marker::PhantomData }
                }
            }

            impl Default for #name {
                fn default() -> Self {
                    Self::new()
                }
            }

            impl #made {
                pub fn builder() -> #name {
                    #name::new()
                }
            }

            #retype
            #(#setters)*
            #options
            #build
        }
    }

    /// Returns the type parameter of each required member: its name, or `R<i>` when that name is taken.
    fn states(&self, required: &[&Member]) -> Vec<Ident> {
        let taken = |state: &str| {
            ["Self", "Option", "Some", "None", "String", "Vec", "Box", "Result", "Default"].contains(&state)
                || self.name == state
                || names_ident(&self.target, state)
                || self.members.iter().any(|m| names_ident(&m.ty, state))
                || names_ident(&self.fixed, state)
        };
        let mut states: Vec<Ident> = Vec::with_capacity(required.len());
        for (i, m) in required.iter().enumerate() {
            let free = !taken(&m.state) && !states.iter().any(|s| *s == m.state);
            states.push(if free { format_ident!("{}", m.state) } else { format_ident!("R{i}") });
        }
        states
    }

    /// Returns the state that a required member of type `t` is in once it is set.
    fn filled(&self, t: &TokenStream) -> TokenStream {
        if self.plain { quote!(::honig::Set<#t>) } else { quote!(::honig::Checked<#t>) }
    }

    /// Returns the setter of the `i`-th required member: it moves its state from `Unset` to set.
    fn set_required(&self, states: &[Ident], i: usize, m: &Member) -> TokenStream {
        let (name, setter, f, t, wire) = (&self.name, &m.setter, &m.name, &m.ty, &m.wire);
        let others: Vec<&Ident> = states.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, s)| s).collect();
        let with = |state: TokenStream| {
            let each = states.iter().enumerate().map(|(j, s)| if j == i { state.clone() } else { quote!(#s) });
            quote!(#name<#(#each),*>)
        };
        let (from, to) = (with(quote!(::honig::Unset)), with(self.filled(t)));
        let generics = (!others.is_empty()).then(|| quote!(<#(#others),*>));
        let (input, store) = if self.plain {
            (quote!(impl Into<#t>), quote!(self.#f = Some(value.into());))
        } else {
            (quote!(impl TryInto<#t, Error: ::core::fmt::Display>), store_parsed(wire, f))
        };
        quote! {
            impl #generics #from {
                pub fn #setter(mut self, value: #input) -> #to {
                    #store
                    self.with_state()
                }
            }
        }
    }

    /// Returns the setters of the optional members, in every state of the builder.
    fn options(&self, generics: Option<&TokenStream>, optional: &[&Member]) -> Option<TokenStream> {
        if optional.is_empty() {
            return None;
        }
        let setters = optional.iter().map(|m| {
            let (setter, f, t, wire) = (&m.setter, &m.name, &m.ty, &m.wire);
            let deprecated = m.deprecated.then(|| quote!(#[deprecated]));
            let (input, store) = if self.plain {
                (quote!(impl Into<#t>), quote!(self.#f = Some(value.into());))
            } else {
                (quote!(impl TryInto<#t, Error: ::core::fmt::Display>), store_parsed(wire, f))
            };
            quote! {
                #deprecated
                pub fn #setter(mut self, value: #input) -> Self {
                    #store
                    self
                }
            }
        });
        let name = &self.name;
        Some(quote! {
            impl #generics #name #generics {
                #(#setters)*
            }
        })
    }

    /// Returns `build`, which exists only once every required member is set.
    fn build(&self, required: &[&Member]) -> TokenStream {
        let name = &self.name;
        let filled = required.iter().map(|m| self.filled(&m.ty));
        let full = (!required.is_empty()).then(|| quote!(<#(#filled),*>));
        let target = &self.target;
        let fixed = &self.fixed;
        if self.plain {
            let fields = self.members.iter().map(|m| {
                let (f, value) = (&m.name, m.finish());
                quote!(#f: #value,)
            });
            return quote! {
                impl #name #full {
                    #[must_use]
                    pub fn build(self) -> #target {
                        #target { #(#fields)* #fixed }
                    }
                }
            };
        }
        let checked = required.iter().map(|m| {
            let f = &m.name;
            quote!(let Some(#f) = self.#f else {
                return Err(::honig::BuildError::value(::honig::Keyword::Required, String::new()));
            };)
        });
        let fields = self.members.iter().map(|m| {
            let f = &m.name;
            if m.required() {
                quote!(#f,)
            } else {
                let value = m.finish();
                quote!(#f: #value,)
            }
        });
        let (made, finish) = match &self.outer {
            Some(outer) => (outer.clone(), quote!(#outer::try_from(value))),
            None => (target.clone(), quote!(Ok(value))),
        };
        quote! {
            impl #name #full {
                pub fn build(self) -> Result<#made, ::honig::BuildError> {
                    if let Some(e) = self.__error {
                        return Err(e);
                    }
                    #(#checked)*
                    let value = #target { #(#fields)* #fixed };
                    #finish
                }
            }
        }
    }
}

/// Returns the statements that store `value` in field `f` unless an earlier value failed to parse: the first error
/// is the one that `build` returns.
fn store_parsed(wire: &Literal, f: &Ident) -> TokenStream {
    quote! {
        let (value, error) = ::honig::__private::parse_unless_failed(#wire, value, self.__error.take());
        self.__error = error;
        self.#f = value.or(self.#f);
    }
}
