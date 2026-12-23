//! The checks of a checked type: the keywords of its schema that its base type does not carry, run by its `try_from`.
//!
//! Numeric bounds are typed per value at generation time (integers get integer bounds). So generated code compares in
//! the own type of the value and never casts. The `pattern` feature of Honig checks `pattern`. Generated code
//! needs it when the description has one.

use std::cell::Cell;

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use super::syntax::{ident, lit};
use crate::emit::rust::space::Space;
use crate::ir::types::{Branch, Constraints, Kind, Leaf, Rest, Ty};

mod expr;
mod numbers;
mod unevaluated;
use expr::{base_of, decode_check, name_matches, pattern_static, pattern_static_of, receiver};
pub(super) use numbers::{
    Bound, Within, decimal_checks, float_checks, integer_bound, integer_checks, integer_range, within_u16,
};
use unevaluated::{unevaluated_checks, unevaluated_item_checks};
/// Checks of `value`, an `&Option<t>`. Nested options peel in one pattern
/// (`if let Some(Some(v))`) and never one `if let` inside another.
fn option_checks<'a>(
    space: &'a Space<'a>,
    mut t: &'a Ty,
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
) -> TokenStream {
    let mut pat = quote!(Some(v));
    loop {
        if let Ty::Option(x) = t {
            pat = quote!(Some(#pat));
            t = x;
        } else if let Ty::Named(id) = t
            && let Kind::Alias(x) = &space.types.get(*id).kind
            && matches!(x, Ty::Option(_) | Ty::Named(_))
        {
            // A named alias is a `type` item: its option peels too.
            t = x;
        } else {
            break;
        }
    }
    let inner = checks(space, t, c, &quote!(v), path, None);
    if inner.is_empty() { inner } else { quote!(if let #pat = #value { #inner }) }
}

/// Returns the length and pattern checks of a `String` value. `own`: the type whose `PATTERN` stores the pattern.
pub(super) fn string_checks(
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
    own: Option<&proc_macro2::Ident>,
) -> TokenStream {
    let pat = c.pattern.as_ref().map(|p| {
        let re = match own {
            Some(n) => pattern_static_of(&quote!(#n::PATTERN)),
            None => pattern_static(p),
        };
        let check = if c.closes { quote!(check_closed_name) } else { quote!(check_pattern) };
        quote!(::honig::__private::#check(out, #path, #re, #value);)
    });
    if c.min_length.is_none() && c.max_length.is_none() {
        return quote!(#pat);
    }
    let (min, max) = (opt_u64(c.min_length), opt_u64(c.max_length));
    let r = receiver(value);
    // A value past `maxLength` is wrong already. Its pattern does not run on it: a pattern that backtracks needs
    // exponential time on a long value that almost matches.
    let pat = match (pat, c.max_length) {
        (Some(pat), Some(m)) => {
            let m = Literal::u64_unsuffixed(m);
            Some(quote!(if n <= #m { #pat }))
        }
        (pat, _) => pat,
    };
    quote! {
        let n = #r.chars().count();
        ::honig::__private::check_len(out, #path, n, #min, #max, ::honig::__private::Counted::Characters);
        #pat
    }
}

/// Returns `not` and `dependentSchemas` of `c` on `value` (an expression of type `&T`) at `path`. A value that decodes
/// as the type of a schema is one that the schema allows.
pub(super) fn subschema_checks(
    space: &Space<'_>,
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
    whole: Whole<'_>,
) -> TokenStream {
    if c.json_checks().is_empty() {
        return TokenStream::new();
    }
    let ty = |n: usize| super::syntax::ty(space, &space.types.subschemas[n].0, false);
    let nots = c.not.iter().map(|&n| {
        let not = ty(n);
        quote! {
            if json.matches::<#not>() {
                ::honig::__private::violation(out, #path, ::honig::__private::Keyword::Not, "matches `not`");
            }
        }
    });
    let dependents = c.dependent_schemas.iter().map(|(name, n)| {
        let (dependent, wire) = (ty(*n), lit(name));
        let present = lit(&format!("`{name}` is present: "));
        quote! {
            if json.get(#wire).is_some()
                && let Err(e) = json.decode_ref::<#dependent>()
            {
                ::honig::__private::violation_of(out, #path, #present, e);
            }
        }
    });
    let conditions = condition_checks(c, &ty, path);
    let branches = branch_count_checks(c, &ty, path);
    let patterns = pattern_checks(c, &ty, path);
    let tuple = tuple_checks(c, &ty, path);
    let also = c.also.iter().map(|&n| {
        let t = ty(n);
        decode_check(&quote!(json), &t, path)
    });
    let values = value_checks(c, path);
    let unevaluated = c.unevaluated.as_ref().map(|(ev, leftover)| unevaluated_checks(ev, *leftover, &ty, path));
    let unevaluated_items =
        c.unevaluated_items.as_ref().map(|(ev, leftover)| unevaluated_item_checks(ev, *leftover, &ty, path));
    let names = names_schema_checks(c, &ty, path);
    let contains = json_contains_checks(c, &ty, path);
    let required =
        (!c.json_dependents.is_empty()).then(|| object_dependent_checks(&c.json_dependents, &quote!(json), path));
    // The checked type binds `json` to its whole value. A value further in binds its own.
    let own = own_buffer(value, whole);
    // A block keeps the own `json` of a value further in to its checks.
    let scoped = own.is_some();
    let checks = quote! {
        #own
        #(#nots)*
        #(#dependents)*
        #conditions
        #branches
        #patterns
        #tuple
        #(#also)*
        #values
        #unevaluated
        #unevaluated_items
        #names
        #contains
        #required
    };
    if scoped { quote!({ #checks }) } else { checks }
}

/// Whether a value is the whole value of a checked type: `Some` of a flag that records whether its checks use `json`,
/// the buffer that the checked type binds. `None` for a value further in, which binds its own buffer.
pub(super) type Whole<'a> = Option<&'a Cell<bool>>;

/// Returns the binding of `json` to `value` (an expression of type `&T`) as a buffer, or `None` for the whole value,
/// whose checked type binds it already.
fn own_buffer(value: &TokenStream, whole: Whole<'_>) -> Option<TokenStream> {
    if let Some(reads) = whole {
        reads.set(true);
        return None;
    }
    Some(quote! {
        let json = ::honig::__private::to_value(#value).unwrap_or_default();
        let json = &::honig::__private::Content::of(&json);
    })
}

/// Returns `contains` of `c` on the items of `value` (a `&` of a list) at `path`: it counts the items of its buffer
/// that decode as the type of the schema, and limits the count to `minContains` and `maxContains`.
fn contains_checks(
    space: &Space<'_>,
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
    whole: Whole<'_>,
) -> TokenStream {
    let Some((n, min, max)) = c.contains else { return TokenStream::new() };
    let ty = super::syntax::ty(space, &space.types.subschemas[n].0, false);
    let (own, bounds) = (own_buffer(value, whole), contains_bounds(min, max, path));
    quote! {
        {
            #own
            let items = json.as_array().unwrap_or_default();
            let hits = items.iter().filter(|item| item.matches::<#ty>()).count();
            #bounds
        }
    }
}

/// Returns `contains` of a schema without `type` on the array in `json`, as [`contains_checks`] on a list.
fn json_contains_checks(c: &Constraints, ty: &dyn Fn(usize) -> TokenStream, path: &TokenStream) -> TokenStream {
    let Some((n, min, max)) = c.json_contains else { return TokenStream::new() };
    let (t, bounds) = (ty(n), contains_bounds(min, max, path));
    quote! {
        if let Some(items) = json.as_array() {
            let hits = items.iter().filter(|item| item.matches::<#t>()).count();
            #bounds
        }
    }
}

/// Returns the checks of `hits`, the items that match `contains`, against `minContains` and `maxContains`.
fn contains_bounds(min: u64, max: Option<u64>, path: &TokenStream) -> TokenStream {
    let at_least = (min > 0).then(|| {
        let min = Literal::u64_unsuffixed(min);
        quote! {
            if hits < #min {
                ::honig::__private::violation(out, #path, ::honig::__private::Keyword::MinContains, format!("must contain at least {} matching item(s), found {hits}", #min));
            }
        }
    });
    let at_most = max.map(|max| {
        let max = Literal::u64_unsuffixed(max);
        quote! {
            if hits > #max {
                ::honig::__private::violation(out, #path, ::honig::__private::Keyword::MaxContains, format!("contains {hits} matching items, more than allowed"));
            }
        }
    });
    quote!(#at_least #at_most)
}

/// Returns `patternProperties` of `c` on the object in `json`: the value of each name that a pattern matches decodes as
/// the type of its schema. With `additionalProperties: false`, a name that is neither declared nor matched is refused.
fn pattern_checks(c: &Constraints, ty: &dyn Fn(usize) -> TokenStream, path: &TokenStream) -> TokenStream {
    if c.pattern_properties.is_empty() && c.closed_to.is_none() {
        return TokenStream::new();
    }
    let closed = c.closed_to.is_some();
    let patterns = c.pattern_properties.iter().map(|(pattern, n)| {
        let schema = ty(*n);
        let re = pattern_static(pattern);
        let matches = name_matches(&re, path);
        let refuse =
            quote!(::honig::__private::violation_of(out, &::honig::__private::InstanceLocation::Key(#path, name), "", e););
        // Without `additionalProperties` nothing else happens on a match: one `if` tests both conditions.
        if closed {
            quote! {
                if #matches {
                    matched = true;
                    if let Err(e) = item.decode_ref::<#schema>() { #refuse }
                }
            }
        } else {
            quote!(if #matches && let Err(e) = item.decode_ref::<#schema>() { #refuse })
        }
    });
    // A name that no pattern matched is the rest: the flag exists only with patterns, and the value is read only when
    // a pattern or the schema of the rest decodes it.
    let patterned = !c.pattern_properties.is_empty();
    let (start, refuse) = match &c.closed_to {
        Some((declared, extra)) => {
            let mut rest = vec![];
            if patterned {
                rest.push(quote!(!matched));
            }
            if !declared.is_empty() {
                let declared = declared.iter().map(|d| lit(d));
                rest.push(quote!(![#(#declared),*].contains(&name)));
            }
            let other = match extra {
                None => {
                    let refuse = quote!(::honig::__private::violation(out, &::honig::__private::InstanceLocation::Key(#path, name), ::honig::__private::Keyword::AdditionalProperties, "no value is allowed here"););
                    if rest.is_empty() { refuse } else { quote!(if #(#rest)&&* { #refuse }) }
                }
                Some(n) => {
                    let t = ty(*n);
                    quote! {
                        if #(#rest &&)* let Err(e) = item.decode_ref::<#t>() {
                            ::honig::__private::violation_of(
                                out,
                                &::honig::__private::InstanceLocation::Key(#path, name),
                                "",
                                e,
                            );
                        }
                    }
                }
            };
            (patterned.then(|| quote!(let mut matched = false;)), Some(other))
        }
        None => (None, None),
    };
    let reads = patterned || c.closed_to.as_ref().is_some_and(|(_, extra)| extra.is_some());
    let item = if reads { quote!(item) } else { quote!(_) };
    quote! {
        if let Some(object) = json.as_object() {
            for (name, #item) in object {
                #start
                #(#patterns)*
                #refuse
            }
        }
    }
}

/// Returns the checks of a value that no keyword needs to look at, or `None`. `false` refuses a value that decoded; an
/// optional one that is absent passes, so `Option` looks inside first.
fn settled_checks(t: &Ty, c: &Constraints, path: &TokenStream) -> Option<TokenStream> {
    (c.never && !matches!(t, Ty::Option(_) | Ty::Indirect(_)))
        .then(|| quote!(::honig::__private::violation(out, #path, ::honig::__private::Keyword::False, "no value is allowed here");))
}

/// Checks of `value` (an expression of type `&T` for `t`) at `path`.
/// Empty when nothing can be violated.
pub(super) fn checks(
    space: &Space<'_>,
    t: &Ty,
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
    whole: Whole<'_>,
) -> TokenStream {
    if let Some(settled) = settled_checks(t, c, path) {
        return settled;
    }
    let json = c.json_checks();
    if !json.is_empty() {
        let held = crate::ir::checked::json_held_by_type(space.types, t, &json);
        let typed = (!held).then(|| subschema_checks(space, c, value, path, whole));
        let rest = checks(space, t, &c.without_json(), value, path, whole);
        return quote!(#typed #rest);
    }
    match t {
        Ty::Option(x) => option_checks(space, x, c, value, path),
        Ty::Indirect(x) => checks(space, x, c, &quote!((#value).as_ref()), path, None),
        Ty::Leaf(Leaf::String) => string_checks(c, value, path, None),
        // A format without its library is a `::honig::Formatted` text: decoding parses the format, and its length and
        // pattern are checked here on its `str`.
        Ty::Leaf(Leaf::Format(f)) if super::syntax::untyped(space.libs, *f) => {
            string_checks(c, &quote!(::core::convert::AsRef::<str>::as_ref(#value)), path, None)
        }
        // A library type keeps no text: its length and pattern run on the text that it writes, its canonical spelling.
        Ty::Leaf(Leaf::Format(_)) => {
            let checks = string_checks(c, &quote!(text.as_str()), path, None);
            if checks.is_empty() { checks } else { quote!(let text = ::honig::__private::format_text(#value); #checks) }
        }
        Ty::Leaf(Leaf::Int(_)) => integer_checks(t, c, value, path),
        Ty::Leaf(Leaf::F32 | Leaf::F64) => float_checks(c, value, path),
        Ty::Leaf(Leaf::Decimal) => decimal_checks(c, value, path, c.decimal128),
        Ty::Leaf(Leaf::Decimal128) => decimal_checks(c, value, path, false),
        Ty::Vec(x) => {
            let len = (c.min_items.is_some() || c.max_items.is_some()).then(|| {
                let (min, max) = (opt_u64(c.min_items), opt_u64(c.max_items));
                let r = receiver(value);
                quote!(::honig::__private::check_len(out, #path, #r.len(), #min, #max, ::honig::__private::Counted::Items);)
            });
            let items = item_checks(space, x, c, value, path);
            let contains = contains_checks(space, c, value, path, whole);
            quote!(#len #items #contains)
        }
        // The length is the type's: only uniqueness, `contains` and the items are checked.
        Ty::Array(x, _) => {
            let items = item_checks(space, x, c, value, path);
            let contains = contains_checks(space, c, value, path, whole);
            quote!(#items #contains)
        }
        Ty::Map(x) => {
            let (map, values) = (map_checks(c, value, path), member_checks(space, x, c, value, path));
            quote!(#map #values)
        }
        Ty::Named(id) => match &space.types.get(*id).kind {
            Kind::Alias(x) => checks(space, x, c, value, path, whole),
            // The fields of a struct share `dependentRequired`, `propertyNames` and the count of properties: the
            // checked type of its shape runs them.
            Kind::Struct(s) => {
                let names = c.property_names.as_deref().map(|n| struct_name_checks(space, s, n, value, path));
                let dependents = dependent_checks(space, s, c, value, path);
                let count = struct_count_checks(space, s, c, value, path);
                quote!(#names #dependents #count)
            }
            // The union of an implied shape (`Object` or `Array`, and `Other`): keywords of one kind beside the shape
            // and the names of an object, on the value by its kind.
            Kind::Union(u) if u.rest || c.property_names.is_some() => implied_checks(c, value, path, whole),
            // A checked type carries its own keywords: other ones beside them are checked on its base.
            Kind::Checked(own) if own.constraints != *c => {
                checks(space, &own.base, c, &base_of(space, own, value), path, None)
            }
            // Any other named type carries its own keywords: only a valid value decodes or is built.
            Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Union(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Checked(_)
            | Kind::Pending => TokenStream::new(),
        },
        Ty::Leaf(Leaf::Any) => any_checks(c, value, path, false),
        Ty::Leaf(Leaf::Binary) => binary_checks(c, value, path, whole),
        Ty::Leaf(_) | Ty::Tuple(_) => TokenStream::new(),
    }
}

/// Returns the checks of base64 bytes: they keep no text, so their length and pattern run on the JSON string that they
/// decode from, or on the one that they write inside a list.
fn binary_checks(c: &Constraints, value: &TokenStream, path: &TokenStream, whole: Whole<'_>) -> TokenStream {
    let text = Constraints {
        min_length: c.min_length,
        max_length: c.max_length,
        pattern: c.pattern.clone(),
        ..Constraints::default()
    };
    if text == Constraints::default() {
        return TokenStream::new();
    }
    let (own, checks) = (own_buffer(value, whole), any_checks(&text, &quote!(json), path, true));
    quote!(#own #checks)
}

/// Returns the checks of `c` on `json`, a `&serde_json::Value`, at the root.
pub(super) fn json_checks(c: &Constraints, json: &TokenStream) -> TokenStream {
    any_checks(c, json, &quote!(&::honig::__private::InstanceLocation::Root), false)
}

/// Returns `propertyNames` on the name in `name`, at the path of that name.
fn name_check(names: &Constraints, path: &TokenStream) -> TokenStream {
    string_checks(names, &quote!(name), &quote!(&::honig::__private::InstanceLocation::Key(#path, name)), None)
}

/// Returns the keywords of one kind beside an implied shape (`required` beside `properties`, `minimum` beside
/// `items`) and `propertyNames`, checked on the buffer of the union by its kind.
fn implied_checks(c: &Constraints, value: &TokenStream, path: &TokenStream, whole: Whole<'_>) -> TokenStream {
    let by_kind = any_checks(c, &quote!(json), path, true);
    let names = c.property_names.as_deref().map(|n| {
        let names = name_checks(n, &quote!(object.iter().map(|(k, _)| &**k)), path);
        quote!(if let ::honig::__private::Content::Map(object) = json { #names })
    });
    if by_kind.is_empty() && names.is_none() {
        return TokenStream::new();
    }
    let own = own_buffer(value, whole);
    quote! {
        {
            #own
            #by_kind
            #names
        }
    }
}

/// Returns `propertyNames` on each name that `keys` (an iterator of `&String`) yields.
fn name_checks(names: &Constraints, keys: &TokenStream, path: &TokenStream) -> TokenStream {
    let check = name_check(names, path);
    quote! {
        for name in #keys {
            #check
        }
    }
}

/// Returns `propertyNames` on the names that a value of `shape` has: each declared property that is present and each
/// name of its map of other properties.
fn struct_name_checks(
    space: &Space<'_>,
    shape: &crate::ir::types::Struct,
    names: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
) -> TokenStream {
    let r = receiver(value);
    let declared = shape.fields.iter().map(|f| {
        let wire = lit(&f.wire);
        let n = super::syntax::snake_ident(&f.name);
        let present = if f.required {
            None
        } else if space.types.nullable(&f.ty).is_some() {
            Some(quote!(!#r.#n.is_absent()))
        } else {
            Some(quote!(#r.#n.is_some()))
        };
        let check = name_check(names, path);
        let check = quote! {{
            let name = #wire;
            #check
        }};
        match present {
            Some(present) => quote!(if #present { #check }),
            None => check,
        }
    });
    let extra = shape.additional.is_some().then(|| {
        let field = ident(&super::syntax::extra_field(shape));
        name_checks(names, &quote!(#r.#field.keys()), path)
    });
    let patterns = (0..shape.patterns.len()).map(|i| {
        let field = super::syntax::pattern_field(shape, i);
        name_checks(names, &quote!(#r.#field.keys()), path)
    });
    quote!(#(#declared)* #extra #(#patterns)*)
}

/// Returns `minProperties` and `maxProperties` on a value of `shape` (`value` is a `&` of it): its declared properties
/// that are present, and the names that it does not declare.
fn struct_count_checks(
    space: &Space<'_>,
    shape: &crate::ir::types::Struct,
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
) -> Option<TokenStream> {
    if c.min_properties.is_none() && c.max_properties.is_none() {
        return None;
    }
    let r = receiver(value);
    // The required ones are always present: one number for all of them.
    let required = shape.fields.iter().filter(|f| f.required).count();
    let optional = shape.fields.iter().filter(|f| !f.required).map(|f| {
        let n = super::syntax::snake_ident(&f.name);
        if space.types.nullable(&f.ty).is_some() {
            quote!(usize::from(!#r.#n.is_absent()))
        } else {
            quote!(usize::from(#r.#n.is_some()))
        }
    });
    let maps = (shape.additional.is_some().then(|| ident(&super::syntax::extra_field(shape))).into_iter())
        .chain((0..shape.patterns.len()).map(|i| super::syntax::pattern_field(shape, i)))
        .map(|field| quote!(#r.#field.len()));
    let terms: Vec<TokenStream> = (required > 0)
        .then(|| {
            let n = Literal::usize_unsuffixed(required);
            quote!(#n)
        })
        .into_iter()
        .chain(optional)
        .chain(maps)
        .collect();
    let count = if terms.is_empty() { quote!(0) } else { quote!(#(#terms)+*) };
    let (min, max) = (opt_u64(c.min_properties), opt_u64(c.max_properties));
    Some(quote! {
        ::honig::__private::check_len(out, #path, #count, #min, #max, ::honig::__private::Counted::Properties);
    })
}

/// Returns `dependentRequired` on the fields of `shape` (`value` is a `&` of it): when a property is present, so are
/// the properties that it requires.
fn dependent_checks(
    space: &Space<'_>,
    shape: &crate::ir::types::Struct,
    c: &Constraints,
    value: &TokenStream,
    path: &TokenStream,
) -> TokenStream {
    let r = receiver(value);
    // How the property `wire` shows that it is absent: `None` for a required field, which always is present. The IR
    // keeps no name whose absence a default hides.
    let absent = |wire: &str| -> Option<(TokenStream, TokenStream)> {
        let f = shape.fields.iter().find(|f| f.wire == wire).filter(|f| !f.required)?;
        let n = super::syntax::snake_ident(&f.name);
        Some(if space.types.nullable(&f.ty).is_some() {
            (quote!(#r.#n.is_absent()), quote!(!#r.#n.is_absent()))
        } else {
            (quote!(#r.#n.is_none()), quote!(#r.#n.is_some()))
        })
    };
    let checks = c.dependent_required.iter().flat_map(|(name, needs)| {
        let when = absent(name);
        needs.iter().filter_map(move |need| {
            // A required property is always there: nothing to check.
            let (_, has) = absent(need)?;
            let message = lit(&format!("`{need}` is required when `{name}` is present"));
            let ok = match &when {
                Some((missing, _)) => quote!(#missing || #has),
                None => has,
            };
            Some(quote!(::honig::__private::record_unless(out, #path, #ok, ::honig::__private::Keyword::DependentRequired, #message);))
        })
    });
    quote!(#(#checks)*)
}

/// Returns `uniqueItems` and the checks of each item for a `Vec` or an array.
fn item_checks(space: &Space<'_>, x: &Ty, c: &Constraints, value: &TokenStream, path: &TokenStream) -> TokenStream {
    let unique = c.unique_items.then(|| quote!(::honig::__private::check_unique(out, #path, #value);));
    let ic = c.item_constraints();
    // The parent path is bound once for every item. The index is `index`: a check of the item's JSON loops over `i`.
    let item =
        checks(space, x, &ic, &quote!(v), &quote!(&::honig::__private::InstanceLocation::Index(base, index)), None);
    let r = receiver(value);
    let each =
        (!item.is_empty()).then(|| quote!({ let base = #path; for (index, v) in #r.iter().enumerate() { #item } }));
    quote!(#unique #each)
}

/// Returns the checks of each value of a map.
fn member_checks(space: &Space<'_>, x: &Ty, c: &Constraints, value: &TokenStream, path: &TokenStream) -> TokenStream {
    let member = checks(
        space,
        x,
        &c.value_constraints(),
        &quote!(v),
        &quote!(&::honig::__private::InstanceLocation::Key(base, key)),
        None,
    );
    if member.is_empty() { member } else { quote!({ let base = #path; for (key, v) in #value { #member } }) }
}

fn opt_u64(v: Option<u64>) -> TokenStream {
    match v {
        Some(n) => {
            let n = Literal::u64_unsuffixed(n);
            quote!(Some(#n))
        }
        None => quote!(None),
    }
}

/// Checks of a `serde_json::Value`, or of a Honig `Content` buffer with `content` (`value` is a `&` of one): each
/// keyword on values of its kind only, as JSON Schema applies `minimum` to numbers and `minLength` to strings.
fn any_checks(c: &Constraints, value: &TokenStream, path: &TokenStream, content: bool) -> TokenStream {
    let format = c.format.as_deref().map(|f| {
        let f = lit(f);
        quote!(::honig::__private::check_format(out, #path, text, #f);)
    });
    let text = string_checks(c, &if content { quote!(text) } else { quote!(text.as_str()) }, path, None);
    let text = quote!(#text #format);
    let number_checks = decimal_checks(c, &quote!(&text), path, c.decimal128);
    let count = |min: Option<u64>, max: Option<u64>, unit: TokenStream| {
        (min.is_some() || max.is_some()).then(|| {
            let (min, max) = (opt_u64(min), opt_u64(max));
            quote!(::honig::__private::check_len(out, #path, n.len(), #min, #max, #unit);)
        })
    };
    let unique = c.unique_items.then(|| {
        let check = if content { quote!(check_unique_content) } else { quote!(check_unique) };
        quote!(::honig::__private::#check(out, #path, n);)
    });
    let items = count(c.min_items, c.max_items, quote!(::honig::__private::Counted::Items));
    let items = (items.is_some() || unique.is_some()).then(|| quote!(#items #unique));
    let has =
        if content { quote!(|name| n.iter().any(|(k, _)| k == name)) } else { quote!(|name| n.contains_key(name)) };
    let required = required_checks(c, &has, path);
    let properties = count(c.min_properties, c.max_properties, quote!(::honig::__private::Counted::Properties));
    let properties = (properties.is_some() || !required.is_empty()).then(|| quote!(#properties #required));
    // Each kind as (its pattern, its checks): a kind without checks passes.
    let ct = quote!(::honig::__private::Content);
    let kinds = if content {
        let number = quote!(#ct::U64(_) | #ct::I64(_) | #ct::F64(_));
        [
            (
                quote!(#ct::Str(text)),
                quote!(#ct::Str(_)),
                (!text.is_empty()).then(|| quote!(let text: &str = text; #text)),
            ),
            (
                quote!(n @ (#number)),
                number,
                (!number_checks.is_empty()).then(|| quote!(let text = n.number_text(); #number_checks)),
            ),
            (quote!(#ct::Seq(n)), quote!(#ct::Seq(_)), items),
            (quote!(#ct::Map(n)), quote!(#ct::Map(_)), properties),
        ]
    } else {
        [
            (
                quote!(serde_json::Value::String(text)),
                quote!(serde_json::Value::String(_)),
                (!text.is_empty()).then_some(text),
            ),
            (
                quote!(serde_json::Value::Number(n)),
                quote!(serde_json::Value::Number(_)),
                (!number_checks.is_empty()).then(|| quote!(let text = n.to_string(); #number_checks)),
            ),
            (quote!(serde_json::Value::Array(n)), quote!(serde_json::Value::Array(_)), items),
            (quote!(serde_json::Value::Object(n)), quote!(serde_json::Value::Object(_)), properties),
        ]
    };
    let checked: Vec<(&TokenStream, &TokenStream)> =
        kinds.iter().filter_map(|(bound, _, checks)| checks.as_ref().map(|c| (bound, c))).collect();
    match checked.as_slice() {
        [] => TokenStream::new(),
        [(pattern, checks)] => quote!(if let #pattern = #value { #checks }),
        _ => {
            let arms = checked.iter().map(|(pattern, checks)| quote!(#pattern => { #checks }));
            let passed = kinds.iter().filter(|(_, _, checks)| checks.is_none()).map(|(_, unbound, _)| unbound);
            let others = if content {
                quote!(#ct::Null | #ct::Bool(_) | #ct::Raw(_))
            } else {
                quote!(serde_json::Value::Null | serde_json::Value::Bool(_))
            };
            quote! {
                match #value {
                    #(#arms)*
                    #others #(| #passed)* => {}
                }
            }
        }
    }
}

/// Returns `required` of `c` on an object whose names `has` (a closure from `&str` to `bool`) looks up.
fn required_checks(c: &Constraints, has: &TokenStream, path: &TokenStream) -> TokenStream {
    if c.required.is_empty() {
        return TokenStream::new();
    }
    let names = c.required.iter().map(|n| lit(n));
    quote!(::honig::__private::check_required(out, #path, #has, &[#(#names),*]);)
}

/// Returns the checks of `c`'s tuple on the list in `json`: each leading item decodes as the type of its schema, then
/// the rest as `items` says.
fn tuple_checks(c: &Constraints, ty: &dyn Fn(usize) -> TokenStream, path: &TokenStream) -> TokenStream {
    let Some((prefix, rest)) = &c.tuple else { return TokenStream::new() };
    let decodes = |n: usize, at: &TokenStream| {
        let t = ty(n);
        decode_check(&quote!(item), &t, &quote!(&::honig::__private::InstanceLocation::Index(#path, #at)))
    };
    let leading = prefix.iter().enumerate().map(|(i, &n)| {
        let item = if i == 0 { quote!(items.first()) } else { quote!(items.get(#i)) };
        let (i, t) = (Literal::usize_unsuffixed(i), ty(n));
        quote! {
            if let Some(item) = #item
                && let Err(e) = item.decode_ref::<#t>()
            {
                let at = ::honig::__private::InstanceLocation::Index(#path, #i);
                ::honig::__private::violation_of(out, &at, "", e);
            }
        }
    });
    let len = Literal::usize_unsuffixed(prefix.len());
    let rest = match rest {
        Rest::Any => None,
        Rest::Refused => Some(quote! {
            if items.len() > #len {
                ::honig::__private::violation(out, &::honig::__private::InstanceLocation::Index(#path, #len), ::honig::__private::Keyword::Items, "no value is allowed here");
            }
        }),
        Rest::Schema(n) => {
            let check = decodes(*n, &quote!(i));
            let skip = (!prefix.is_empty()).then(|| quote!(.skip(#len)));
            Some(quote!(for (i, item) in items.iter().enumerate() #skip { #check }))
        }
    };
    // A value of another kind has no items to check.
    quote! {
        let items = json.as_array().unwrap_or_default();
        #(#leading)*
        #rest
    }
}

/// Returns the checks of `c` on the map `value`: its size, its names and the names it must have.
fn map_checks(c: &Constraints, value: &TokenStream, path: &TokenStream) -> TokenStream {
    let r = receiver(value);
    let len = (c.min_properties.is_some() || c.max_properties.is_some()).then(|| {
        let (min, max) = (opt_u64(c.min_properties), opt_u64(c.max_properties));
        quote!(::honig::__private::check_len(out, #path, #r.len(), #min, #max, ::honig::__private::Counted::Properties);)
    });
    let names = c.property_names.as_deref().map(|n| name_checks(n, &quote!(#r.keys()), path));
    let required = required_checks(c, &quote!(|name| #r.contains_key(name)), path);
    let dependents = object_dependent_checks(&c.dependent_required, &r, path);
    quote!(#len #names #required #dependents)
}

/// Returns `dependentRequired` on the map or JSON object `object`: when a name is present, each that it needs is.
fn object_dependent_checks(
    dependents: &[(String, Vec<String>)],
    object: &TokenStream,
    path: &TokenStream,
) -> TokenStream {
    let checks = dependents.iter().map(|(name, needs)| {
        let needs = needs.iter().map(|need| {
            let (message, need) = (lit(&format!("`{need}` is required when `{name}` is present")), lit(need));
            quote!(::honig::__private::record_unless(out, #path, #object.contains_key(#need), ::honig::__private::Keyword::DependentRequired, #message);)
        });
        let name = lit(name);
        quote!(if #object.contains_key(#name) { #(#needs)* })
    });
    quote!(#(#checks)*)
}

/// Returns the checks of [`Constraints::enum_values`] and [`Constraints::const_value`] on `json`.
fn value_checks(c: &Constraints, path: &TokenStream) -> TokenStream {
    let one_of_values = c.enum_values.as_ref().map(|values| {
        let values = values.iter().map(super::syntax::json_tokens);
        quote! {
            static VALUES: std::sync::OnceLock<Vec<serde_json::Value>> = std::sync::OnceLock::new();
            if !VALUES.get_or_init(|| vec![#(#values),*]).iter().any(|v| ::honig::__private::content_equal(json, v)) {
                ::honig::__private::violation(out, #path, ::honig::__private::Keyword::Enum, "is not one of the allowed values");
            }
        }
    });
    let constant = c.const_value.as_ref().map(|v| {
        let (message, v) = (lit(&format!("must be {v}")), super::syntax::json_tokens(v));
        quote! {
            static VALUE: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
            if !::honig::__private::content_equal(json, VALUE.get_or_init(|| #v)) {
                ::honig::__private::violation(out, #path, ::honig::__private::Keyword::Const, #message);
            }
        }
    });
    quote!(#one_of_values #constant)
}

/// Returns the checks of [`Constraints::conditions`] on `json`.
fn condition_checks(c: &Constraints, ty: &dyn Fn(usize) -> TokenStream, path: &TokenStream) -> TokenStream {
    let conditions = c.conditions.iter().map(|&(cond, then, otherwise)| {
        // Each branch as (the `let` that its error binds, the violation).
        let branch = |b: usize, name: &str| {
            let (b, name) = (ty(b), lit(&format!("`{name}`: ")));
            (
                quote!(let Err(e) = json.decode_ref::<#b>()),
                quote!(::honig::__private::violation_of(out, #path, #name, e);),
            )
        };
        let cond = ty(cond);
        let matched = quote!(json.matches::<#cond>());
        match (then.map(|b| branch(b, "then")), otherwise.map(|b| branch(b, "else"))) {
            (Some((then, v)), Some((otherwise, w))) => quote! {
                if #matched {
                    if #then { #v }
                } else if #otherwise {
                    #w
                }
            },
            (Some((then, v)), None) => quote!(if #matched && #then { #v }),
            (None, Some((otherwise, w))) => quote!(if !#matched && #otherwise { #w }),
            (None, None) => TokenStream::new(),
        }
    });
    quote!(#(#conditions)*)
}

/// Returns `propertyNames` of `c` when no text check covers it: each name of the object in `json`, as a JSON string,
/// decodes as the type of the schema.
fn names_schema_checks(c: &Constraints, ty: &dyn Fn(usize) -> TokenStream, path: &TokenStream) -> TokenStream {
    let Some(n) = c.names_schema else { return TokenStream::new() };
    let t = ty(n);
    quote! {
        if let Some(object) = json.as_object() {
            for (name, _) in object {
                if !::honig::__private::Content::Str(name.into()).matches::<#t>() {
                    ::honig::__private::violation(out, &::honig::__private::InstanceLocation::Key(#path, name), ::honig::__private::Keyword::PropertyNames, "is not an allowed property name");
                }
            }
        }
    }
}

/// Returns the counts of the branches of a union that its type cannot judge alone, on `json`: exactly one of `oneOf`,
/// one at least of `anyOf`.
fn branch_count_checks(c: &Constraints, ty: &dyn Fn(usize) -> TokenStream, path: &TokenStream) -> TokenStream {
    // Whether `json` matches one branch.
    let hit = |b: &Branch| match b {
        Branch::Schema(n) => {
            let t = ty(*n);
            quote!(json.matches::<#t>())
        }
        Branch::Required(names) => {
            let has = names.iter().map(|n| quote!(json.contains_key(#n)));
            quote!((json.as_object().is_none() || #(#has)&&*))
        }
    };
    let one_of = (!c.one_of.is_empty()).then(|| {
        let branches = c.one_of.iter().map(hit);
        quote! {
            let hits = [#(#branches),*]
                .into_iter()
                .filter(|hit| *hit)
                .count();
            if hits != 1 {
                ::honig::__private::violation(out, #path, ::honig::__private::Keyword::OneOf, format!("matches {hits} of `oneOf`, not exactly one"));
            }
        }
    });
    // One branch: the value fails it. Several: it decodes as none.
    let any_of = match c.any_of.as_slice() {
        [] => None,
        [b] => {
            let h = hit(b);
            Some(quote! {
                if !#h {
                    ::honig::__private::violation(out, #path, ::honig::__private::Keyword::AnyOf, "matches none of `anyOf`");
                }
            })
        }
        branches => {
            let branches = branches.iter().map(hit);
            Some(quote! {
                if !(#(#branches)||*) {
                    ::honig::__private::violation(out, #path, ::honig::__private::Keyword::AnyOf, "matches none of `anyOf`");
                }
            })
        }
    };
    quote!(#one_of #any_of)
}
