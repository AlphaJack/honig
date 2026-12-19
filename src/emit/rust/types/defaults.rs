//! Spec defaults: their Rust expressions and the `Default` of a struct.

use proc_macro2::TokenStream;
use quote::quote;

use quote::format_ident;

use super::super::syntax::{ident, lit, snake_ident, ty};

use crate::emit::rust::names::{pascal, snake};
use crate::emit::rust::space::Space;
use crate::ir::types::{Checked, Field, Int, Kind, Leaf, Struct, Ty, TypeId};

/// Returns the literal `v` as an expression of type `t` (`qualify`: `types::` paths)
/// if it fits. That is scalars and string/integer enums through aliases. A default that its schema refuses never gets
/// here: it fails generation.
pub(crate) fn default_expr(space: &Space<'_>, t: &Ty, v: &serde_json::Value, qualify: bool) -> Option<TokenStream> {
    literal_expr(space, t, v, qualify)
}

/// Returns [`default_expr`] when the default is a literal of `t`.
pub(super) fn literal_expr(space: &Space<'_>, t: &Ty, v: &serde_json::Value, qualify: bool) -> Option<TokenStream> {
    use proc_macro2::Literal;
    let t = space.types.unalias(t);
    Some(match (t, v) {
        (Ty::Leaf(Leaf::String), serde_json::Value::String(x)) if x.is_empty() => quote!(String::new()),
        (Ty::Leaf(Leaf::String), serde_json::Value::String(x)) => {
            let x = lit(x);
            quote!(#x.to_owned())
        }
        (Ty::Leaf(Leaf::Bool), serde_json::Value::Bool(b)) => quote!(#b),
        (Ty::Leaf(Leaf::Int(Int::I8)), serde_json::Value::Number(n)) => {
            let l = Literal::i8_suffixed(i8::try_from(n.as_i64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::I16)), serde_json::Value::Number(n)) => {
            let l = Literal::i16_suffixed(i16::try_from(n.as_i64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::I32)), serde_json::Value::Number(n)) => {
            let l = Literal::i32_suffixed(i32::try_from(n.as_i64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::I64)), serde_json::Value::Number(n)) => {
            let l = Literal::i64_suffixed(n.as_i64()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U8)), serde_json::Value::Number(n)) => {
            let l = Literal::u8_suffixed(u8::try_from(n.as_u64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U16)), serde_json::Value::Number(n)) => {
            let l = Literal::u16_suffixed(u16::try_from(n.as_u64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U32)), serde_json::Value::Number(n)) => {
            let l = Literal::u32_suffixed(u32::try_from(n.as_u64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U64)), serde_json::Value::Number(n)) => {
            let l = Literal::u64_suffixed(n.as_u64()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::F64), serde_json::Value::Number(n)) => {
            let l = Literal::f64_suffixed(n.as_f64()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::F32), serde_json::Value::Number(n)) => {
            #[expect(clippy::cast_possible_truncation, reason = "an f32 field's default is written as f32")]
            let l = Literal::f32_suffixed(n.as_f64()? as f32);
            quote!(#l)
        }
        (Ty::Option(inner), _) => {
            let inner = literal_expr(space, inner, v, qualify)?;
            quote!(Some(#inner))
        }
        (Ty::Vec(inner), serde_json::Value::Array(items)) => {
            let items = items.iter().map(|v| literal_expr(space, inner, v, qualify)).collect::<Option<Vec<_>>>()?;
            quote!(vec![#(#items),*])
        }
        (Ty::Named(id), serde_json::Value::Object(values)) if matches!(space.types.get(*id).kind, Kind::Struct(_)) => {
            return struct_literal(space, *id, values, qualify);
        }
        (Ty::Named(id), _) => {
            let kind = &space.types.get(*id).kind;
            if let Kind::Const(value) = kind {
                return (value == v).then(|| ty(space, t, qualify));
            }
            if let Kind::Checked(c) = kind {
                // Built without the checks: the test of the documented examples checks the default. A string checked
                // by its length alone borrows the literal.
                let inner = if let (serde_json::Value::String(x), true) = (v, length_only(c)) {
                    let x = lit(x);
                    quote!(::std::borrow::Cow::Borrowed(#x))
                } else {
                    literal_expr(space, &c.base, v, qualify)?
                };
                let t = ty(space, &Ty::Named(space.declared(*id)), qualify);
                return Some(quote!(#t(#inner)));
            }
            return enum_default(kind, &ty(space, t, qualify), v);
        }
        _ => return None,
    })
}

/// Does the [`default_expr`] of `v` of type `t` call `to_owned`? Code that may not need the value calls it in a closure.
pub(crate) fn owns_text(space: &Space<'_>, t: &Ty, v: &serde_json::Value) -> bool {
    let t = space.types.unalias(t);
    let checked = |c: &Checked| c.base == Ty::Leaf(Leaf::String) && !length_only(c);
    v.is_string()
        && (*t == Ty::Leaf(Leaf::String)
            || matches!(t, Ty::Named(id) if matches!(&space.types.get(*id).kind, Kind::Checked(c) if checked(c))))
}

/// Returns the struct `id` with the property values `values`, as a struct literal. A property left out takes its own
/// default or none. `None` when a value is no literal or the struct keeps undeclared properties.
fn struct_literal(
    space: &Space<'_>,
    id: TypeId,
    values: &serde_json::Map<String, serde_json::Value>,
    qualify: bool,
) -> Option<TokenStream> {
    let Kind::Struct(s) = &space.types.get(id).kind else { return None };
    if s.additional.is_some() || !s.patterns.is_empty() {
        return None;
    }
    let t = ty(space, &Ty::Named(id), qualify);
    let fields = s.fields.iter().map(|f| {
        let n = snake_ident(&f.name);
        let (value_ty, stored) = field_value(space, f);
        let value = match (values.get(&f.wire), stored) {
            (Some(serde_json::Value::Null), Some(true)) => quote!(::honig::Nullable::Null),
            (Some(v), stored) => {
                let v = literal_expr(space, value_ty, v, qualify)?;
                match stored {
                    None => v,
                    Some(false) => quote!(Some(#v)),
                    Some(true) => quote!(::honig::Nullable::Value(#v)),
                }
            }
            // A default without a required property does not decode: generation refuses it. So the property has its own.
            (None, None) => {
                let default_fn = format_ident!("default_{}", snake(&f.name));
                quote!(#t::#default_fn())
            }
            (None, Some(true)) => quote!(::honig::Nullable::Absent),
            (None, Some(false)) => quote!(None),
        };
        Some(quote!(#n: #value))
    });
    let fields = fields.collect::<Option<Vec<_>>>()?;
    Some(quote!(#t { #(#fields),* }))
}

/// Is `c` a string checked by its length alone? It holds a `Cow`, so that `from_static` and a default borrow a
/// literal. A `pattern` or a `format` cannot run in a `const fn`.
pub(super) fn length_only(c: &Checked) -> bool {
    let mut rest = c.constraints.clone();
    let (min, max) = (rest.min_length.take(), rest.max_length.take());
    c.base == Ty::Leaf(Leaf::String)
        && rest == crate::ir::types::Constraints::default()
        && (min.is_some() || max.is_some())
}

/// Returns the default of an enum: the variant of a listed value. So a `const fn` can set it. A value the enum does not
/// list has no default.
pub(super) fn enum_default(kind: &Kind, t: &TokenStream, v: &serde_json::Value) -> Option<TokenStream> {
    let name = match (kind, v) {
        (Kind::StrEnum(values), serde_json::Value::String(x)) => {
            values.iter().find(|e| e.wire == *x).map(|e| pascal(&e.name))
        }
        (Kind::IntEnum(values), serde_json::Value::Number(n)) => {
            let wanted = n.as_i64()?;
            values.iter().find(|(_, value)| *value == wanted).map(|(name, _)| pascal(name))
        }
        _ => None,
    }?;
    let name = ident(&name);
    Some(quote!(#t::#name))
}

/// Returns the type of the value in field `f` and how the struct stores it: `None` as that type, `Some(false)` in an
/// `Option`, `Some(true)` in a `Nullable`.
pub(crate) fn field_value<'t>(space: &'t Space<'_>, f: &'t Field) -> (&'t Ty, Option<bool>) {
    if f.required || field_default(space, f).is_some() {
        return (&f.ty, None);
    }
    space.types.nullable(&f.ty).map_or((&f.ty, Some(false)), |inner| (inner, Some(true)))
}

/// Returns the spec default of a field as an expression when it has one that fits. An object or a list that is no
/// literal decodes from its JSON text: generation checked that it does.
pub(super) fn field_default(space: &Space<'_>, f: &Field) -> Option<TokenStream> {
    let v = f.default.as_ref()?;
    let literal = default_expr(space, &f.ty, v, false);
    if literal.is_some() || !decoded_default(f) {
        return literal;
    }
    let text = proc_macro2::Literal::byte_string(v.to_string().as_bytes());
    Some(quote!(::honig::__private::json_decode(None, #text).expect("generation checked the default")))
}

/// Is the default of `f` an object or a list? It decodes from its JSON text.
fn decoded_default(f: &Field) -> bool {
    f.default.as_ref().is_some_and(|v| v.is_array() || v.is_object())
}

/// Returns whether `f`'s `default_<field>` can be a `const fn`. A literal is; `to_owned`, an enum's `From` and
/// decoding are not.
pub(super) fn const_default(space: &Space<'_>, f: &Field) -> bool {
    let t = space.types.unalias(&f.ty);
    let t = if let Ty::Option(inner) = t { space.types.unalias(inner) } else { t };
    !matches!(t, Ty::Leaf(Leaf::String) | Ty::Named(_)) && !decoded_default(f)
}

/// Does `s` take no required argument? Then it has a `Default`. With one it has none: `..Default::default()` would
/// still compile after the description adds a required field, and the new field would start as an empty value.
pub(super) fn struct_default(space: &Space<'_>, s: &Struct) -> bool {
    !s.fields.iter().any(|f| is_arg(space, f))
}

/// Is `f` required with no spec default and more than one value? Then `new` accepts it as an argument.
pub(super) fn is_arg(space: &Space<'_>, f: &Field) -> bool {
    f.required && field_default(space, f).is_none() && !is_unit(space, f)
}

/// Is `f` required with one value, which `new` and `Default` fill in: a `const` unit struct or `null`?
pub(super) fn is_unit(space: &Space<'_>, f: &Field) -> bool {
    f.required
        && match space.types.unalias(&f.ty) {
            Ty::Leaf(Leaf::Unit) => true,
            Ty::Named(c) => matches!(space.types.get(*c).kind, Kind::Const(_)),
            Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) | Ty::Option(_) | Ty::Indirect(_) => {
                false
            }
        }
}

/// Returns the one value of a field that [`is_unit`], of type `t`: `()`, or `t {}` for a unit struct. Braces: `t` may
/// be an alias of the unit struct, which is no value by its name.
pub(super) fn unit_value(space: &Space<'_>, f: &Field, t: &TokenStream) -> TokenStream {
    if matches!(space.types.unalias(&f.ty), Ty::Leaf(Leaf::Unit)) { quote!(()) } else { quote!(#t {}) }
}
