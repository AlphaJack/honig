//! Builders that accept each value by name. `builders::Name` is a struct with a field for each required value, so the
//! compiler reports the ones that a literal leaves out. Each field accepts any type that converts into the member's.
//! `optional::Name` is the value with its required members set: it has a setter for each optional one.

use proc_macro2::{Ident, Literal, TokenStream};
use quote::{format_ident, quote};

use super::names::pascal;
use super::syntax::{builder_setter, lit, names_ident, names_types, snake_ident};
use crate::ir::names::Name;

/// One member of a builder: a field of a struct or a parameter of an operation.
pub(crate) struct Member {
    name: Ident,
    setter: Ident,
    param: String,
    ty: TokenStream,
    wire: Literal,
    deprecated: bool,
    /// Is the member's type `()`? A `plain` builder then accepts `()` itself: `Some(value.into())` would pass a unit
    /// value to a function (`clippy::unit_arg`).
    unit: bool,
    /// What an optional member is until its setter runs. `None` for a required one.
    optional: Option<Optional>,
}

/// How an optional member starts and is set.
struct Optional {
    start: TokenStream,
    /// The variant that a set value is wrapped in: `Some`.
    set: Option<TokenStream>,
}

impl Member {
    /// Returns the required member `name` of type `ty`, which the wire spells `wire`.
    pub(crate) fn new(name: &Name, ty: TokenStream, wire: &str) -> Self {
        Self {
            name: snake_ident(name),
            setter: builder_setter(name),
            param: pascal(name),
            ty,
            wire: lit(wire),
            deprecated: false,
            unit: false,
            optional: None,
        }
    }

    /// Marks the setter of an optional member `#[deprecated]` when `deprecated`.
    pub(crate) const fn deprecated(mut self, deprecated: bool) -> Self {
        self.deprecated = deprecated;
        self
    }

    /// Marks a member whose type is `()` when `unit`.
    pub(crate) const fn unit(mut self, unit: bool) -> Self {
        self.unit = unit;
        self
    }

    /// Makes the member optional: `None` until it is set.
    pub(crate) fn option(mut self) -> Self {
        self.optional = Some(Optional { start: quote!(None), set: Some(quote!(Some)) });
        self
    }

    /// Makes the member optional: `start` until it is set.
    pub(crate) fn optional(mut self, start: TokenStream) -> Self {
        self.optional = Some(Optional { start, set: None });
        self
    }

    /// Makes the member optional and nullable: `Nullable::Absent` until it is set, `Nullable::Value` after.
    pub(crate) fn nullable(mut self) -> Self {
        let (start, set) = (quote!(::honig::Nullable::Absent), Some(quote!(::honig::Nullable::Value)));
        self.optional = Some(Optional { start, set });
        self
    }

    /// Returns the bound of a type that converts into the member's.
    fn bound(&self, plain: bool) -> TokenStream {
        let t = &self.ty;
        if plain { quote!(Into<#t>) } else { quote!(TryInto<#t, Error: std::fmt::Display>) }
    }

    /// Returns the setter of an optional member on `optional::Name`.
    fn set(&self, plain: bool, optional: &Optional) -> TokenStream {
        let (f, wire) = (&self.name, &self.wire);
        let set = |value: TokenStream| optional.set.as_ref().map_or_else(|| value.clone(), |set| quote!(#set(#value)));
        let body = if plain {
            let value = set(if self.unit { quote!(value) } else { quote!(value.into()) });
            quote! {
                self.0.#f = #value;
                self
            }
        } else {
            let value = set(quote!(value));
            quote!(Self(self.0.set(#wire, value, |built, value| built.#f = #value)))
        };
        let this = if plain { quote!(mut self) } else { quote!(self) };
        self.setter(plain, &this, &quote!(Self), &body)
    }

    /// Returns the setter with this receiver, return type and body.
    fn setter(&self, plain: bool, this: &TokenStream, returns: &TokenStream, body: &TokenStream) -> TokenStream {
        let (setter, t, bound) = (&self.setter, &self.ty, self.bound(plain));
        let deprecated = self.deprecated.then(|| quote!(#[deprecated]));
        let input = if plain && self.unit { t.clone() } else { quote!(impl #bound) };
        quote! {
            #deprecated
            pub fn #setter(#this, value: #input) -> #returns {
                #body
            }
        }
    }
}

/// A builder of `target`, named `name`.
pub(crate) struct Builder {
    /// The name of the builder's types.
    pub(crate) name: Ident,
    /// The type that the builder fills in.
    pub(crate) target: TokenStream,
    /// The checked type that `build` converts the filled-in value into with `TryFrom`.
    pub(crate) outer: Option<TokenStream>,
    /// Does each value convert with `Into` and `build` return the value, as nothing can fail to parse?
    pub(crate) plain: bool,
    pub(crate) members: Vec<Member>,
    /// The fields that the builder sets itself, each ending in a comma: `kind: types::JarKind {},`.
    pub(crate) fixed: TokenStream,
}

/// The items of one builder, for the module `builders` and the module `optional`.
pub(crate) struct Items {
    pub(crate) required: TokenStream,
    /// `None` when the value has no optional member.
    pub(crate) optional: Option<TokenStream>,
}

impl Builder {
    /// Returns the struct of the required values and the struct with the setters of the optional ones.
    pub(crate) fn items(&self) -> Items {
        let (name, params) = (&self.name, self.params());
        let bounds: Vec<TokenStream> = params
            .iter()
            .filter_map(|(p, m)| Some((p.as_ref()?, m.bound(self.plain))))
            .map(|(p, b)| quote!(#p: #b))
            .collect();
        let args: Vec<&Ident> = params.iter().filter_map(|(p, _)| p.as_ref()).collect();
        let (generics, args) =
            ((!args.is_empty()).then(|| quote!(<#(#bounds),*>)), (!args.is_empty()).then(|| quote!(<#(#args),*>)));
        let fields = params.iter().map(|(p, m)| {
            let (f, t) = (&m.name, &m.ty);
            p.as_ref().map_or_else(|| quote!(pub #f: #t,), |p| quote!(pub #f: #p,))
        });
        let fields = if params.is_empty() { quote!(;) } else { quote!({ #(#fields)* }) };
        let optional: Vec<(&Member, &Optional)> =
            self.members.iter().filter_map(|m| Some((m, m.optional.as_ref()?))).collect();
        let setters = optional.iter().map(|(m, _)| {
            let setter = &m.setter;
            let body = quote!(Into::<super::optional::#name>::into(self).#setter(value));
            m.setter(self.plain, &quote!(self), &quote!(super::optional::#name), &body)
        });
        let start = if optional.is_empty() {
            // A builder without members stores nothing: `build` consumes it all the same.
            let consume = params.is_empty().then(|| quote!(let Self = self;));
            let (value, finish) = (self.start(&params, &quote!(self)), self.finish());
            if self.plain { quote!(#consume #value) } else { quote!(#consume let value = #value; #finish) }
        } else {
            quote!(Into::<super::optional::#name>::into(self).build())
        };
        let build = self.build(&start);
        let convert = (!optional.is_empty()).then(|| self.convert(&params, generics.as_ref(), args.as_ref()));
        let head = quote!(#[derive(Debug)] #[must_use = "a builder does nothing until `build`"]);
        let required = quote! {
            #head
            pub struct #name #generics #fields

            impl #generics #name #args {
                #(#setters)*
                #build
            }

            #convert
        };
        let optional = (!optional.is_empty()).then(|| {
            let setters = optional.iter().map(|(m, o)| m.set(self.plain, o));
            let (target, finish) = (&self.target, self.finish());
            let (inner, built) = if self.plain {
                (target.clone(), quote!(self.0))
            } else if self.outer.is_some() {
                (quote!(::honig::__private::Builder<#target>), quote!(let value = self.0.build()?; #finish))
            } else {
                (quote!(::honig::__private::Builder<#target>), quote!(self.0.build()))
            };
            let build = self.build(&built);
            quote! {
                #head
                pub struct #name(pub(super) #inner);

                impl #name {
                    #(#setters)*
                    #build
                }
            }
        });
        Items { required, optional }
    }

    /// Returns the conversion of `builders::Name` into `optional::Name`, which each optional setter starts with. It is an
    /// item of `builders`, so `optional` does not refer back to that module.
    fn convert(
        &self,
        params: &[(Option<Ident>, &Member)],
        generics: Option<&TokenStream>,
        args: Option<&TokenStream>,
    ) -> TokenStream {
        let name = &self.name;
        // Only a struct with a field is read.
        let given = if params.is_empty() { quote!(_) } else { quote!(required) };
        let start = self.start(params, &quote!(required));
        let start = if self.plain { start } else { quote!(::honig::__private::Builder::start(|| Ok(#start))) };
        quote! {
            impl #generics From<#name #args> for super::optional::#name {
                fn from(#given: #name #args) -> Self {
                    Self(#start)
                }
            }
        }
    }

    /// Returns the calls that let a client method accept each struct of a `plain` builder of `Params` without `build`.
    pub(crate) fn args(&self) -> TokenStream {
        let given = self.params().into_iter().filter_map(|(p, m)| {
            let t = &m.ty;
            p.map(|p| quote!(#p: #t))
        });
        let optional = self.members.iter().any(|m| m.optional.is_some());
        let optional = optional.then(|| quote!(::honig::built_arg!(optional::Params);));
        quote!(::honig::built_arg!(#(#given),*); #optional)
    }

    /// Returns each required member with its type parameter: its name, or `R<i>` when that name is taken. A member that
    /// accepts its own type only has none.
    fn params(&self) -> Vec<(Option<Ident>, &Member)> {
        let taken = |param: &str| {
            PRELUDE.contains(&param)
                || self.name == param
                || names_ident(&self.target, param)
                || self.members.iter().any(|m| names_ident(&m.ty, param))
                || names_ident(&self.fixed, param)
        };
        let mut params: Vec<(Option<Ident>, &Member)> = vec![];
        for (i, m) in self.members.iter().filter(|m| m.optional.is_none()).enumerate() {
            let free = !taken(&m.param) && !params.iter().any(|(p, _)| p.as_ref().is_some_and(|p| *p == m.param));
            let param = if free { format_ident!("{}", m.param) } else { format_ident!("R{i}") };
            params.push(((!(self.plain && m.unit)).then_some(param), m));
        }
        params
    }

    /// Returns the filled-in value: the required members from the fields of `given`, the others at their start. The
    /// expression returns the first value that does not parse with `?`.
    fn start(&self, params: &[(Option<Ident>, &Member)], given: &TokenStream) -> TokenStream {
        let required = params.iter().map(|(p, m)| {
            let (f, wire) = (&m.name, &m.wire);
            if !self.plain {
                quote!(#f: ::honig::__private::parse_field(#wire, #given.#f)?,)
            } else if p.is_some() {
                quote!(#f: #given.#f.into(),)
            } else {
                quote!(#f: #given.#f,)
            }
        });
        let optional = self.members.iter().filter_map(|m| Some((&m.name, &m.optional.as_ref()?.start)));
        let (optional, starts): (Vec<_>, Vec<_>) = optional.unzip();
        let (target, fixed) = (&self.target, &self.fixed);
        quote!(#target { #(#required)* #(#optional: #starts,)* #fixed })
    }

    /// Returns the result of a builder that is not `plain` from the filled-in `value`.
    fn finish(&self) -> TokenStream {
        self.outer.as_ref().map_or_else(|| quote!(Ok(value)), |outer| quote!(#outer::try_from(value)))
    }

    /// Returns `build` with this body.
    fn build(&self, body: &TokenStream) -> TokenStream {
        let made = self.outer.as_ref().unwrap_or(&self.target);
        if self.plain {
            quote!(#[must_use] pub fn build(self) -> #made { #body })
        } else {
            quote!(pub fn build(self) -> Result<#made, ::honig::BuildError> { #body })
        }
    }
}

/// Returns the modules `builders` and `optional` with the items of `builders`, each with `import` when it refers to
/// `types`. They are modules of their own: `builders::User` cannot clash with a schema named `UserBuilder`, and a
/// builder gets the name of its type.
pub(crate) fn modules(builders: &[Items], import: impl Fn(bool) -> Option<TokenStream>) -> TokenStream {
    let module = |name: &str, items: Vec<&TokenStream>| {
        (!items.is_empty()).then(|| {
            let (name, import) = (format_ident!("{name}"), import(items.iter().any(|i| names_types(i))));
            quote!(pub mod #name { #import #(#items)* })
        })
    };
    let required = module("builders", builders.iter().map(|b| &b.required).collect());
    let optional = module("optional", builders.iter().filter_map(|b| b.optional.as_ref()).collect());
    quote!(#required #optional)
}

/// The names that the code of a builder takes from the prelude: a type parameter would shadow one.
const PRELUDE: [&str; 14] = [
    "Box", "Default", "Err", "From", "Into", "None", "Ok", "Option", "Result", "Self", "Some", "String", "TryInto",
    "Vec",
];
