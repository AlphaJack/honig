//! The bounds and `multipleOf` of integers, floats and decimals, typed per value so generated code never casts.

use honig::__private::DECIMAL_BASE;
use proc_macro2::{Literal, TokenStream};
use quote::{ToTokens, quote};
use serde_json::Number;

use super::expr::{deref, receiver};
use crate::emit::rust::syntax::{ident, lit};
use crate::ir::types::{Constraints, Int, Leaf, Ty};

/// Returns the least and the greatest value of integer type `t`. Any type that is no smaller integer is an `i64`.
pub(crate) fn integer_range(t: &Ty) -> (i128, i128) {
    if let Ty::Leaf(Leaf::Int(int)) = t { int.range() } else { Int::I64.range() }
}

/// Does `c` keep every value of integer type `t` from 0 to `u16::MAX`? Then it converts into a `usize`, which has at
/// least 16 bits, on every target.
pub(crate) fn within_u16(t: &Ty, c: &Constraints) -> bool {
    let (lo, hi) = integer_span(t, c);
    lo >= 0 && hi <= i128::from(u16::MAX)
}

/// Returns the least and the most value of integer type `t` that the bounds of `c` leave.
fn integer_span(t: &Ty, c: &Constraints) -> (i128, i128) {
    let (mut lo, mut hi) = integer_range(t);
    if let Some(n) = &c.minimum {
        lo = lo.max(whole_bound(n, true));
    }
    if let Some(n) = &c.exclusive_minimum {
        lo = lo.max(whole_bound(n, false).saturating_add(1));
    }
    if let Some(n) = &c.maximum {
        hi = hi.min(whole_bound(n, false));
    }
    if let Some(n) = &c.exclusive_maximum {
        hi = hi.min(whole_bound(n, true).saturating_sub(1));
    }
    (lo, hi)
}

/// Returns what `given`, a bound of kind `bound`, leaves of the values of integer type `t`.
pub(crate) fn integer_bound(given: &Number, bound: Bound, t: &Ty) -> Within {
    let (lo, hi) = integer_range(t);
    bound.within(whole_bound(given, bound.rounds_up()), lo, hi)
}

/// Returns the range and `multipleOf` of an integer type, checked exactly. A bound becomes an integer of the type: a
/// fraction rounds inward. A bound that every value of the type meets is left out. One that no value meets refuses
/// every value: `maximum: -1` on a `uint8` leaves none. `multipleOf` is exact too, through its decimal text: an
/// integer is a multiple of `2.5` when it is one of `5`.
pub(crate) fn integer_checks(t: &Ty, c: &Constraints, value: &TokenStream, path: &TokenStream) -> TokenStream {
    let val = deref(value);
    let (lo, hi) = integer_range(t);
    let mut none = None;
    let mut bounds: [Option<TokenStream>; 4] = [None, None, None, None];
    let keywords = [
        ("minimum", "Minimum", c.minimum.as_ref(), Bound::AtLeast),
        ("maximum", "Maximum", c.maximum.as_ref(), Bound::AtMost),
        ("exclusiveMinimum", "ExclusiveMinimum", c.exclusive_minimum.as_ref(), Bound::Above),
        ("exclusiveMaximum", "ExclusiveMaximum", c.exclusive_maximum.as_ref(), Bound::Below),
    ];
    for (slot, (keyword, variant, given, bound)) in bounds.iter_mut().zip(keywords) {
        let Some(given) = given else { continue };
        match integer_bound(given, bound, t) {
            Within::Every => {}
            Within::No => {
                none.get_or_insert_with(|| {
                    let message =
                        lit(&format!("`{keyword}: {given}` leaves no value of this integer type, not even {{got}}"));
                    (message, ident(variant))
                });
            }
            Within::Some(whole) => {
                *slot = Some(Literal::i128_unsuffixed(whole).into_token_stream());
            }
        }
    }
    if let Some((msg, keyword)) = none {
        // No value can be valid: the range and `multipleOf` add nothing.
        return quote!({
            let got = #val;
            ::honig::__private::violation(out, #path, ::honig::__private::Keyword::#keyword, format!(#msg));
        });
    }
    let range = bounds.iter().any(Option::is_some).then(|| {
        let b = bounds_expr(bounds);
        quote!(::honig::__private::check_range(out, #path, #val, #b);)
    });
    let multiple = c.multiple_of.as_ref().and_then(|m| {
        let msg = lit(&format!("is not a multiple of {m}"));
        match integer_modulus(m)? {
            // Every integer is a multiple of `1` and of `0.5`.
            1 => None,
            // Only `0` is a multiple of a modulus past every value of the type.
            m if m > hi.max(-lo) => Some(quote!(::honig::__private::record_unless(out, #path, #val == 0, ::honig::__private::Keyword::MultipleOf, #msg);)),
            m => {
                let m = Literal::i128_unsuffixed(m);
                Some(quote!(::honig::__private::record_unless(out, #path, i128::from(#val) % #m == 0, ::honig::__private::Keyword::MultipleOf, #msg);))
            }
        }
    });
    quote!(#range #multiple)
}

/// Which side of a value a bound keyword limits, and whether it includes the bound itself.
#[derive(Clone, Copy)]
pub(crate) enum Bound {
    /// `minimum`: the value is the bound or more.
    AtLeast,
    /// `maximum`: the value is the bound or less.
    AtMost,
    /// `exclusiveMinimum`: the value is more than the bound.
    Above,
    /// `exclusiveMaximum`: the value is less than the bound.
    Below,
}

/// What a bound leaves of the values of an integer type.
pub(crate) enum Within {
    /// Every value meets it: it needs no check.
    Every,
    /// No value meets it.
    No,
    /// Some values meet it: it is checked as this bound.
    Some(i128),
}

impl Bound {
    /// Does the bound round a fraction up? An inclusive minimum and an exclusive maximum do: `minimum: 1.5` is `2`
    /// and `exclusiveMaximum: 1.5` is `< 2`.
    const fn rounds_up(self) -> bool {
        matches!(self, Self::AtLeast | Self::Below)
    }

    /// Returns what the whole bound `b` leaves of the values from `lo` to `hi`.
    const fn within(self, b: i128, lo: i128, hi: i128) -> Within {
        let (every, no) = match self {
            Self::AtLeast => (b <= lo, b > hi),
            Self::AtMost => (b >= hi, b < lo),
            Self::Above => (b < lo, b >= hi),
            Self::Below => (b > hi, b <= lo),
        };
        if every {
            Within::Every
        } else if no {
            Within::No
        } else {
            Within::Some(b)
        }
    }
}

/// Returns a bound as a whole number, rounded up or down. One past `MAX_WHOLE` in magnitude is past every integer type:
/// it stays past it.
pub(super) fn whole_bound(n: &Number, up: bool) -> i128 {
    if let Some(i) = n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)) {
        return i;
    }
    let f = n.as_f64().unwrap_or_default();
    let r = if up { f.ceil() } else { f.floor() };
    if r >= MAX_WHOLE {
        i128::MAX
    } else if r <= -MAX_WHOLE {
        i128::MIN
    } else {
        whole(r)
    }
}

/// Returns the integer whose multiples are the integers that are multiples of `m`, from the decimal text of `m`. An
/// integer is a multiple of `p / 10^k` when it is one of `p` with its factors of 2 and 5 that `10^k` has removed:
/// `2.5` is `25 / 10`, so `5`. `None` for a `multipleOf` that is not positive or does not fit an `i128`; a modulus past
/// `i128` is `i128::MAX`, past every integer type.
pub(super) fn integer_modulus(m: &Number) -> Option<i128> {
    let (digits, scale) = crate::json::decimal_parts(m)?;
    if digits == 0 {
        return None;
    }
    if scale >= 0 {
        let modulus = (0..scale).try_fold(digits, |acc, _| acc.checked_mul(DECIMAL_BASE)).unwrap_or(u128::MAX);
        return Some(i128::try_from(modulus).unwrap_or(i128::MAX));
    }
    let mut modulus = digits;
    for factor in DECIMAL_BASE_FACTORS {
        for _ in 0..scale.unsigned_abs() {
            if !modulus.is_multiple_of(factor) {
                break;
            }
            modulus /= factor;
        }
    }
    Some(i128::try_from(modulus).unwrap_or(i128::MAX))
}

/// The prime factors of the base of decimal text.
const DECIMAL_BASE_FACTORS: [u128; 2] = [2, 5];

/// Returns an integral `f64` (finite and below 1e30 in magnitude) as an integer.
#[expect(clippy::cast_possible_truncation, reason = "callers pass finite integral values far inside i128")]
const fn whole(r: f64) -> i128 {
    r as i128
}

pub(crate) fn float_checks(c: &Constraints, value: &TokenStream, path: &TokenStream) -> TokenStream {
    let val = deref(value);
    let bound = |n: &Option<Number>| {
        n.as_ref()
            .and_then(Number::as_f64)
            .filter(|f| f.is_finite())
            .map(|f| Literal::f64_unsuffixed(f).into_token_stream())
    };
    let bounds = [&c.minimum, &c.maximum, &c.exclusive_minimum, &c.exclusive_maximum];
    let range = bounds.iter().any(|b| b.is_some()).then(|| {
        let b = bounds_expr(bounds.map(bound));
        quote!(::honig::__private::check_range(out, #path, #val, #b);)
    });
    // Exact, through the decimal text of the value and of `multipleOf`: `0.07` is a multiple of `0.01`.
    let multiple = positive(c.multiple_of.as_ref()).map(|m| {
        let m = lit(&m.to_string());
        quote!(::honig::__private::check_multiple(out, #path, #val, #m);)
    });
    quote!(#range #multiple)
}

/// Returns `::honig::__private::Bounds` with the bounds given as `[minimum, maximum, exclusiveMinimum, exclusiveMaximum]`.
fn bounds_expr(given: [Option<TokenStream>; 4]) -> TokenStream {
    let all = given.iter().all(Option::is_some);
    let set = ["min", "max", "exclusive_min", "exclusive_max"]
        .into_iter()
        .zip(given)
        .filter_map(|(name, b)| b.map(|b| (ident(name), b)))
        .map(|(name, b)| quote!(#name: Some(#b),));
    let rest = (!all).then(|| quote!(..::honig::__private::Bounds::NONE));
    quote!(::honig::__private::Bounds { #(#set)* #rest })
}

/// Returns a `multipleOf` that is a positive number. JSON Schema allows no other.
pub(super) fn positive(m: Option<&Number>) -> Option<&Number> {
    m.filter(|m| m.as_f64().is_some_and(|f| f.is_finite() && f > 0.0))
}

/// Returns the range and `multipleOf` of a `Decimal` value (an `&Decimal` expression), checked exactly on its digits,
/// and the limits of IEEE 754 decimal128 on them when `limits` (`format: decimal128` on a type that does not hold them).
pub(crate) fn decimal_checks(c: &Constraints, value: &TokenStream, path: &TokenStream, limits: bool) -> TokenStream {
    let r = receiver(value);
    let bounds = [&c.minimum, &c.maximum, &c.exclusive_minimum, &c.exclusive_maximum];
    let range = bounds.iter().any(|b| b.is_some()).then(|| {
        let b = bounds_expr(bounds.map(|b| b.as_ref().map(|n| lit(&n.to_string()).into_token_stream())));
        quote!(::honig::__private::check_decimal_range(out, #path, #r.as_str(), #b);)
    });
    let multiple = positive(c.multiple_of.as_ref()).map(|m| {
        let m = lit(&m.to_string());
        quote!(::honig::__private::check_multiple_text(out, #path, #r.as_str(), #m);)
    });
    // `format: decimal128`: the digits that IEEE 754 decimal128 represents.
    let limits = limits.then(|| quote!(::honig::__private::check_decimal128(out, #path, #r.as_str());));
    quote!(#range #multiple #limits)
}

/// Bounds past this have no whole `i128` worth writing: they are left unchecked.
const MAX_WHOLE: f64 = 1e30;

#[cfg(test)]
mod tests {
    /// An exclusive bound at the edge of the range still excludes the edge: `exclusiveMinimum: 0` of a `u8` refuses 0,
    /// and `exclusiveMinimum: -1` refuses no value.
    #[test]
    fn a_bound_at_the_edge_of_the_range_still_checks() {
        use super::{Bound, Within};
        let (lo, hi) = (0, 255);
        assert!(matches!(Bound::Above.within(-1, lo, hi), Within::Every));
        assert!(matches!(Bound::Above.within(0, lo, hi), Within::Some(0)));
        assert!(matches!(Bound::Above.within(255, lo, hi), Within::No));
        assert!(matches!(Bound::Below.within(256, lo, hi), Within::Every));
        assert!(matches!(Bound::Below.within(255, lo, hi), Within::Some(255)));
        assert!(matches!(Bound::Below.within(0, lo, hi), Within::No));
        assert!(matches!(Bound::AtLeast.within(0, lo, hi), Within::Every));
        assert!(matches!(Bound::AtMost.within(255, lo, hi), Within::Every));
    }

    /// An integer bound stays as written. A fraction rounds the way the bound needs, and one past every integer type
    /// stays past it.
    #[test]
    fn a_bound_rounds_toward_its_integers() {
        let n = |v: serde_json::Value| serde_json::from_value::<serde_json::Number>(v).unwrap();
        assert_eq!(super::whole_bound(&n(serde_json::json!(-3)), true), -3);
        assert_eq!(super::whole_bound(&n(serde_json::json!(2.5)), true), 3);
        assert_eq!(super::whole_bound(&n(serde_json::json!(2.5)), false), 2);
        assert_eq!(super::whole_bound(&n(serde_json::json!(1e40)), false), i128::MAX);
        assert_eq!(super::whole_bound(&n(serde_json::json!(-1e40)), true), i128::MIN);
    }

    /// The integer multiples of a `multipleOf`: `2.5` allows the multiples of 5, `0.1` every integer and `30` its own.
    /// Zero allows none.
    #[test]
    fn an_integer_modulus_keeps_the_factors_of_ten_it_needs() {
        let modulus = |v: serde_json::Value| super::integer_modulus(&serde_json::from_value(v).unwrap());
        assert_eq!(modulus(serde_json::json!(2.5)), Some(5));
        assert_eq!(modulus(serde_json::json!(0.1)), Some(1));
        assert_eq!(modulus(serde_json::json!(30)), Some(30));
        assert_eq!(modulus(serde_json::json!(0)), None);
    }

    /// A `multipleOf` counts only when it is a positive number.
    #[test]
    fn only_a_positive_multiple_counts() {
        let positive = |v: serde_json::Value| super::positive(Some(&serde_json::from_value(v).unwrap())).is_some();
        assert!(positive(serde_json::json!(0.5)));
        assert!(!positive(serde_json::json!(0)) && !positive(serde_json::json!(-2)));
    }
}
