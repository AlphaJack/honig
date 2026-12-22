//! Checked types: scalars that only `TryFrom` and decoding build, with their checks and constructors.

use std::cell::Cell;

use proc_macro2::{Ident, TokenStream};
use quote::quote;

use super::defaults;
use super::enums::reads_added;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{has_float, holds, lit, pascal_ident, ty, type_ident};
use crate::ir::types::{Branch, Checked, Constraints, Kind, Leaf, Presence, Struct, Ty, TypeDef, TypeId};

/// Does the checked integer `c` convert into a `usize`? Only when its bounds keep it from 0 to `u16::MAX`.
fn converts_into_usize(kind: Base, c: &Checked) -> bool {
    kind == Base::Int && crate::emit::rust::checks::within_u16(&c.base, &c.constraints)
}

/// The base of a checked newtype as its impls tell it apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    Str,
    Int,
    Float,
    Decimal,
    /// Any other base, or keywords checked on the whole value (`if`, `not`, ...): its checks are those of `checks`.
    Other,
}

impl Base {
    /// Returns how the checked type `c` is written.
    const fn of(c: &Checked) -> Self {
        match &c.base {
            Ty::Leaf(Leaf::String) => Self::Str,
            Ty::Leaf(Leaf::F32 | Leaf::F64) => Self::Float,
            Ty::Leaf(Leaf::Decimal | Leaf::Decimal128) => Self::Decimal,
            Ty::Leaf(Leaf::Int(_)) => Self::Int,
            Ty::Leaf(_)
            | Ty::Named(_)
            | Ty::Vec(_)
            | Ty::Array(..)
            | Ty::Tuple(_)
            | Ty::Map(_)
            | Ty::Option(_)
            | Ty::Indirect(_) => Self::Other,
        }
    }
}

/// Returns the checks of the checked type `n` of `base`, which an earlier type `first` with the same base and keywords
/// runs. With `json` the checks also see the value as JSON.
fn checked_alias(n: &proc_macro2::Ident, first: &proc_macro2::Ident, base: &TokenStream, json: bool) -> TokenStream {
    if json {
        return quote! {
            impl #n {
                fn checked(value: #base, json: &::honig::__private::Content<'_>) -> Result<Self, ::honig::BuildError> {
                    #first::checked(value, json).map(|v| Self(v.0))
                }
            }
            ::honig::checked_json!(#n, #base);
        };
    }
    quote! {
        impl TryFrom<#base> for #n {
            type Error = ::honig::BuildError;
            fn try_from(value: #base) -> Result<Self, ::honig::BuildError> {
                #first::try_from(value).map(|v| Self(v.0))
            }
        }
    }
}

/// Returns `new` for a checked integer whose only limits are its bounds: a `const fn` that returns `None` for a value
/// outside them, as `NonZeroU8::new` does. `None` when another keyword also limits the value, or a bound is negative
/// for an unsigned base.
fn literal_constructor(n: &proc_macro2::Ident, base: &TokenStream, ty: &Ty, c: &Constraints) -> Option<TokenStream> {
    use crate::emit::rust::checks::{Bound, Within, integer_bound, integer_range};
    let mut rest = c.clone();
    let bounds = [
        (rest.minimum.take(), Bound::AtLeast, quote!(>=)),
        (rest.exclusive_minimum.take(), Bound::Above, quote!(>)),
        (rest.maximum.take(), Bound::AtMost, quote!(<=)),
        (rest.exclusive_maximum.take(), Bound::Below, quote!(<)),
    ];
    if rest != Constraints::default() {
        return None;
    }
    let (mut tests, mut none, mut given_any) = (vec![], false, false);
    for (given, bound, op) in bounds {
        let Some(given) = given else { continue };
        given_any = true;
        // A bound past the range of the type is a literal that does not compile: it is met by every value or by none.
        match integer_bound(&given, bound, ty) {
            Within::Every => {}
            Within::No => none = true,
            Within::Some(b) => tests.push((bound, op, b)),
        }
    }
    let literal = proc_macro2::Literal::i128_unsuffixed;
    let tests: Vec<TokenStream> = match tests.as_slice() {
        // Equal bounds allow one value: `value == b`, not `value >= b && value <= b`.
        [(Bound::AtLeast, _, a), (Bound::AtMost, _, b)] if a == b => {
            let b = literal(*b);
            vec![quote!(value == #b)]
        }
        _ => {
            let (lo, hi) = integer_range(ty);
            tests
                .into_iter()
                .map(|(bound, op, b)| {
                    // At an end of the type a bound leaves one value: clippy denies `value >= i32::MAX`.
                    let one = matches!(bound, Bound::AtLeast) && b == hi || matches!(bound, Bound::AtMost) && b == lo;
                    let op = if one { quote!(==) } else { op };
                    let b = literal(b);
                    quote!(value #op #b)
                })
                .collect()
        }
    };
    let (arg, body) = match (none, tests.is_empty()) {
        (true, _) => (quote!(_), quote!({ None })),
        (false, true) => (quote!(value), quote!({ Some(Self(value)) })),
        (false, false) => (quote!(value), quote!({ if #(#tests)&&* { Some(Self(value)) } else { None } })),
    };
    given_any.then(|| {
        quote! {
            impl #n {
                #[must_use]
                pub const fn new(#arg: #base) -> Option<Self> #body
            }
        }
    })
}

/// Returns `from_static` of the string type `n` checked by its length alone ([`defaults::length_only`]): a constant can
/// hold one.
fn str_literal_constructor(n: &proc_macro2::Ident, c: &Constraints) -> TokenStream {
    // Every length is `0` or more: a `u64` compared with `>= 0` is a warning in the crate of the user.
    let tests: Vec<TokenStream> = match (c.min_length.filter(|&m| m > 0), c.max_length) {
        (Some(min), Some(max)) if min == max => vec![quote!(n == #min)],
        // No length is below `0`: `n <= 0` is a compare that clippy denies.
        (_, Some(0)) => vec![quote!(n == 0)],
        (min, max) => min.map(|m| quote!(n >= #m)).into_iter().chain(max.map(|m| quote!(n <= #m))).collect(),
    };
    let value = quote!(Some(Self(::std::borrow::Cow::Borrowed(value))));
    let body = if tests.is_empty() {
        value
    } else {
        quote! {
            let n = ::honig::__private::char_count(value) as u64;
            if #(#tests)&&* { #value } else { None }
        }
    };
    quote! {
        impl #n {
            #[must_use]
            pub const fn from_static(value: &'static str) -> Option<Self> {
                #body
            }
        }
    }
}

/// Returns the `Deserialize` of the checked type `n` of `ty`, written `base`: the base decodes the text of its library
/// formats checked, as a field of it would. Otherwise checks that use the value as `json` see it buffered once: as its
/// text when the base decodes from that.
fn decoding(space: &Space<'_>, n: &Ident, base: &TokenStream, ty: &Ty, json: bool) -> TokenStream {
    match holds(space, ty) {
        Some(h) => quote!(::honig::checked_deserialize!(#n, #base, read #h);),
        None if json && space.reads_text(ty) => quote!(::honig::checked_deserialize!(#n, #base, once);),
        None if json => quote!(::honig::checked_deserialize!(#n, #base, buffered);),
        None => quote!(::honig::checked_deserialize!(#n, #base);),
    }
}

/// Emits a checked newtype. `TryFrom` and decoding check the keywords of its schema and return the first that the
/// value breaks. The impls shared by every checked type of one base are a macro (see `checked_macros`).
pub(super) fn checked_type(
    items: &mut Vec<TokenStream>,
    doc: &TokenStream,
    space: &Space<'_>,
    id: TypeId,
    def: &TypeDef,
    c: &Checked,
) {
    let n = type_ident(&def.name);
    let path = quote!(&::honig::__private::InstanceLocation::Root);
    let base = ty(space, &c.base, false);
    let kind = Base::of(c);
    // A scalar's own checks leave out `not`: it is checked here. `checks::checks` checks it for any other base.
    // Whether the checks use `json`, the whole value as a buffer that the checked type binds.
    let json = Cell::new(false);
    let subschemas = (!matches!(kind, Base::Other)).then(|| {
        crate::emit::rust::checks::subschema_checks(space, &c.constraints, &quote!(&value), &path, Some(&json))
    });
    let (checks, derive, consts) = match kind {
        Base::Str => {
            let pat = c.constraints.pattern.as_deref().map(|p| {
                let p = lit(p);
                quote!(impl #n { pub const PATTERN: &'static str = #p; })
            });
            let checks =
                crate::emit::rust::checks::string_checks(&c.constraints, &quote!(value.as_str()), &path, Some(&n));
            (checks, quote!(PartialEq, Eq, Hash, PartialOrd, Ord,), pat)
        }
        Base::Float => {
            let checks = crate::emit::rust::checks::float_checks(&c.constraints, &quote!(&value), &path);
            (checks, quote!(Copy, PartialEq, PartialOrd,), None)
        }
        Base::Decimal => {
            let limits = c.constraints.decimal128 && c.base == Ty::Leaf(Leaf::Decimal);
            let checks = crate::emit::rust::checks::decimal_checks(&c.constraints, &quote!(&value), &path, limits);
            (checks, quote!(PartialEq, Eq, Hash,), None)
        }
        Base::Int => {
            let checks = crate::emit::rust::checks::integer_checks(&c.base, &c.constraints, &quote!(&value), &path);
            (checks, quote!(Copy, PartialEq, Eq, Hash, PartialOrd, Ord,), None)
        }
        Base::Other => {
            let checks =
                crate::emit::rust::checks::checks(space, &c.base, &c.constraints, &quote!(&value), &path, Some(&json));
            // A member that the server added meets no keyword of the description: a lenient client accepts it as it is.
            let added = matches!(&c.base, Ty::Named(inner) if {
                let inner = space.types.get(*inner);
                matches!(&inner.kind, Kind::Union(union) if reads_added(inner, union))
            });
            let checks = if added { quote!(if !matches!(value, #base::Other(_)) { #checks }) } else { checks };
            let eq = (!has_float(space, &Ty::Named(id))).then(|| quote!(Eq,));
            let de = decoding(space, &n, &base, &c.base, json.get());
            (checks, quote!(PartialEq, #eq), Some(de))
        }
    };
    let literal_str = defaults::length_only(c).then(|| str_literal_constructor(&n, &c.constraints));
    let inner = if literal_str.is_some() { quote!(::std::borrow::Cow<'static, str>) } else { base.clone() };
    let shared = match kind {
        Base::Str => quote!(#literal_str ::honig::checked_str_impls!(#n);),
        Base::Decimal => quote!(::honig::checked_decimal_impls!(#n, #base);),
        Base::Int | Base::Float => {
            let literal =
                (kind == Base::Int).then(|| literal_constructor(&n, &base, &c.base, &c.constraints)).flatten();
            let count = converts_into_usize(kind, c).then(|| quote!(, usize));
            quote!(#literal ::honig::checked_num_impls!(#n, #base #count);)
        }
        Base::Other => other_impls(space, c, &n, &base),
    };
    let first = space.checked_first(id).map(|first| type_ident(&space.types.get(first).name));
    let text = text_checks(space, c, &path);
    // A text of a format checks its length and pattern before decoding parses the format. Otherwise an earlier
    // checked type of the same base and keywords checks for this one.
    let build = match (&text, first) {
        (Some(text), first) => checked_text(&n, &base, first, text),
        (None, Some(first)) => checked_alias(&n, &first, &base, json.get()),
        (None, None) => checked_try_from(&n, &base, subschemas.as_ref(), &checks, literal_str.is_some(), json.get()),
    };
    // `checked_text!` decodes it too.
    let consts = if text.is_some() { None } else { consts };
    items.push(quote! {
        #doc
        #[derive(Debug, Clone, #derive serde::Serialize)]
        #[serde(transparent)]
        pub struct #n(pub(super) #inner);
        #consts
        #build
        #shared
    });
}

/// Returns the impls of the checked type `n` over `base`, neither text nor a number, and `From` of each branch of `c`
/// that converts into it without its check ([`unchecked_branches`]).
fn other_impls(space: &Space<'_>, c: &Checked, n: &proc_macro2::Ident, base: &TokenStream) -> TokenStream {
    let conversions = unchecked_branches(space, c).into_iter().map(|(variant, branch)| {
        quote! {
            impl From<#branch> for #n {
                fn from(branch: #branch) -> Self {
                    Self(#base::#variant(branch))
                }
            }
        }
    });
    quote!(::honig::checked_impls!(#n, #base); #(#conversions)*)
}

/// Returns the variant and type of each branch of the checked union `c` that converts into it without its check. That
/// holds when the union's only keyword is the `oneOf` of its branches, beside `type: object`, and every other branch
/// requires a property that the branch's struct has no field for and no map of other properties to carry: its value
/// then matches its own branch alone.
fn unchecked_branches(space: &Space<'_>, c: &Checked) -> Vec<(proc_macro2::Ident, TokenStream)> {
    let types = space.types;
    let Ty::Named(inner) = &c.base else { return vec![] };
    let Kind::Union(union) = &types.get(*inner).kind else { return vec![] };
    let rest = Constraints { one_of: vec![], also: vec![], ..c.constraints.clone() };
    let object = |i: &usize| {
        types
            .subschemas
            .get(*i)
            .is_some_and(|(t, k)| *t == Ty::Map(Box::new(Ty::Leaf(Leaf::Any))) && *k == Constraints::default())
    };
    if rest != Constraints::default() || !c.constraints.also.iter().all(object) {
        return vec![];
    }
    let structs: Option<Vec<(TypeId, &Struct)>> = c
        .constraints
        .one_of
        .iter()
        .map(|b| {
            let Branch::Schema(i) = b else { return None };
            let Some((Ty::Named(id), k)) = types.subschemas.get(*i) else { return None };
            let Kind::Struct(s) = &types.get(*id).kind else { return None };
            (*k == Constraints::default()).then_some((*id, s))
        })
        .collect();
    let Some(structs) = structs else { return vec![] };
    let excludes = |own: &Struct, other: &Struct| {
        own.additional.is_none()
            && own.patterns.is_empty()
            && other
                .fields
                .iter()
                .any(|f| f.presence == Presence::Required && !own.fields.iter().any(|o| o.wire == f.wire))
    };
    union
        .variants
        .iter()
        .filter_map(|v| {
            let Ty::Named(id) = &v.ty else { return None };
            let (_, own) = structs.iter().find(|(s, _)| s == id)?;
            structs
                .iter()
                .filter(|(s, _)| s != id)
                .all(|(_, other)| excludes(own, other))
                .then(|| (pascal_ident(&v.name), ty(space, &v.ty, false)))
        })
        .collect()
}

/// Returns `TryFrom` and `Deserialize` of the checked text `n` through `checked_text!`: `first` checks for it, or else
/// its own `check_text` runs `checks`.
fn checked_text(
    n: &proc_macro2::Ident,
    base: &TokenStream,
    first: Option<proc_macro2::Ident>,
    checks: &TokenStream,
) -> TokenStream {
    let own = first.is_none().then(|| {
        quote! {
            impl #n {
                fn check_text(text: &str) -> Result<(), ::honig::BuildError> {
                    ::honig::__private::collect_violations(|out| { #checks })
                }
            }
        }
    });
    let checker = first.unwrap_or_else(|| n.clone());
    quote!(#own ::honig::checked_text!(#n, #base, #checker);)
}

/// Returns the length and pattern checks of `text` when `c` is the `Formatted` text of a format that has them and no
/// other keyword.
fn text_checks(space: &Space<'_>, c: &Checked, path: &TokenStream) -> Option<TokenStream> {
    let k = &c.constraints;
    let formatted = matches!(c.base, Ty::Leaf(Leaf::Format(f)) if crate::emit::rust::syntax::formatted(space.libs, f));
    let only_text = !k.never && k.json_checks().is_empty();
    let has_text = k.min_length.is_some() || k.max_length.is_some() || k.pattern.is_some();
    (formatted && only_text && has_text).then(|| crate::emit::rust::checks::string_checks(k, &quote!(text), path, None))
}

/// Returns `TryFrom<base>` of the checked type `n`: it runs `subschemas` and `checks` on the value. Checks that look
/// into the value as JSON use one buffer of it, written out once.
fn checked_try_from(
    n: &proc_macro2::Ident,
    base: &TokenStream,
    subschemas: Option<&TokenStream>,
    checks: &TokenStream,
    into: bool,
    reads_json: bool,
) -> TokenStream {
    // `into`: the type holds the value as another type than `base` (a `Cow` of a `String`).
    let value = if into { quote!(value.into()) } else { quote!(value) };
    // A bound that every value of the type meets leaves no check.
    let body = if quote!(#subschemas #checks).is_empty() {
        quote!(Ok(Self(#value)))
    } else {
        quote!(::honig::__private::collect_violations(|out| { #subschemas #checks }).map(|()| Self(#value)))
    };
    if !reads_json {
        return quote! {
            impl TryFrom<#base> for #n {
                type Error = ::honig::BuildError;
                fn try_from(value: #base) -> Result<Self, ::honig::BuildError> {
                    #body
                }
            }
        };
    }
    // The checks see the value as JSON: from the text that it was decoded from, or from the value written out once.
    quote! {
        impl #n {
            fn checked(value: #base, json: &::honig::__private::Content<'_>) -> Result<Self, ::honig::BuildError> {
                #body
            }
        }
        ::honig::checked_json!(#n, #base);
    }
}
