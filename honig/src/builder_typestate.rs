//! Builders that accept every value by name: one type parameter per required value, so `build` exists once each is set.
//! Each setter accepts `impl TryInto` and keeps the first value that does not parse; `build` returns it, or the
//! value. A builder whose values cannot fail (`plain`) accepts `impl Into` and `build` returns the value.

use std::fmt;

use crate::BuildError;

/// A required value that a builder has not got yet.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unset;

/// A required value that a builder got. `None` when it did not parse: the builder stores the error. Only a setter
/// builds one:
///
/// ```compile_fail
/// let _ = honig::Checked(Some(1));
/// ```
#[derive(Debug, Clone)]
pub struct Checked<T>(Option<T>);

impl<T> Checked<T> {
    #[doc(hidden)]
    pub const fn new(value: Option<T>) -> Self {
        Self(value)
    }

    #[doc(hidden)]
    pub fn into_inner(self) -> Option<T> {
        self.0
    }
}

/// A required value that a `plain` builder got.
#[derive(Debug, Clone)]
pub struct Set<T>(T);

impl<T> Set<T> {
    #[doc(hidden)]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    #[doc(hidden)]
    pub fn into_inner(self) -> T {
        self.0
    }
}

/// Returns `value` parsed into the type of `wire`, or the first error. After an error nothing is parsed.
#[doc(hidden)]
pub fn parse_unless_failed<T, V>(
    wire: &'static str,
    value: V,
    error: Option<BuildError>,
) -> (Option<T>, Option<BuildError>)
where
    V: TryInto<T>,
    V::Error: fmt::Display,
{
    if error.is_some() {
        return (None, error);
    }
    match crate::builder::parse_field(wire, value) {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e)),
    }
}

/// Writes a builder `$builder` of `$target`: one type parameter per required value, `Unset` until its setter runs.
/// Each setter accepts `impl TryInto` and keeps the first value that does not parse; `build` exists once every
/// required value is set and returns that error, or the value (through `TryFrom` into `$outer` when given, for the
/// rules across fields).
///
/// - `required { field (setter): Generic: Type = "wire" }`
/// - `optional { field (setter): Type = "wire" => wrap, start }`: `wrap` is `some`, `value` or `nullable`
/// - `fixed { field: start }`: values that no setter sets
///
/// With `plain` before `$builder` no value can fail: each setter accepts `impl Into` and `build` returns the value.
#[doc(hidden)]
#[macro_export]
macro_rules! typestate_builder {
    (
        plain $builder:ident => $($target:ident)::+;
        required { $($field:ident $(($setter:ident))? : $gen:ident : $ty:ty = $wire:literal),* $(,)? }
        optional {
            $(
                $(#[$oattr:meta])* $ofield:ident $(($osetter:ident))? : $oty:ty = $owire:literal
                $(=> $wrap:ident, $ostart:expr)?
            ),* $(,)?
        }
        fixed { $($xfield:ident : $xstart:expr),* $(,)? }
    ) => {
        /// Takes each value by name. `build` exists once every required one is set.
        #[allow(clippy::allow_attributes, clippy::struct_field_names, reason = "its fields are those of the type that it builds")]
        #[derive(Debug)]
        #[must_use = "a builder does nothing until `build`"]
        pub struct $builder<$($gen = $crate::Unset),*> {
            $($field: $gen,)*
            $($ofield: Option<$oty>,)*
        }

        impl $builder {
            pub const fn new() -> Self {
                Self { $($field: $crate::Unset,)* $($ofield: None,)* }
            }
        }

        impl $($target)::+ {
            /// Starts a builder that accepts each value by name. Its `build` exists once every required property is
            /// set.
            pub fn builder() -> $builder {
                $builder::new()
            }
        }

        impl ::core::default::Default for $builder {
            fn default() -> Self {
                Self::new()
            }
        }

        $crate::typestate_builder!(@given $builder [] [$($field $(($setter))? : $gen : $ty),*] [$($ofield),*]);

        #[allow(clippy::allow_attributes, unused_mut, reason = "a builder without optional values")]
        impl<$($gen),*> $builder<$($gen),*> {
            $($crate::typestate_builder!(@set_plain $(#[$oattr])* $ofield $(($osetter))? : $oty);)*
        }

        impl $builder<$($crate::Set<$ty>),*> {
            /// Returns the value.
            #[must_use]
            pub fn build(self) -> $($target)::+ {
                $($target)::+ {
                    $($field: self.$field.into_inner(),)*
                    $($ofield: match self.$ofield {
                        Some(v) => $crate::typestate_builder!(@wrap $($wrap)? v),
                        None => $crate::typestate_builder!(@start $($ostart)?),
                    },)*
                    $($xfield: $xstart,)*
                }
            }
        }
    };
    (
        $builder:ident => $($target:ident)::+ $(, try_from $($outer:ident)::+)?;
        required { $($field:ident $(($setter:ident))? : $gen:ident : $ty:ty = $wire:literal),* $(,)? }
        optional {
            $(
                $(#[$oattr:meta])* $ofield:ident $(($osetter:ident))? : $oty:ty = $owire:literal
                $(=> $wrap:ident, $ostart:expr)?
            ),* $(,)?
        }
        fixed { $($xfield:ident : $xstart:expr),* $(,)? }
    ) => {
        /// Takes each value by name. `build` exists once every required one is set.
        #[allow(clippy::allow_attributes, clippy::struct_field_names, reason = "its fields are those of the type that it builds")]
        #[derive(Debug)]
        #[must_use = "a builder does nothing until `build`"]
        pub struct $builder<$($gen = $crate::Unset),*> {
            $($field: $gen,)*
            __error: Option<$crate::BuildError>,
            $($ofield: Option<$oty>,)*
        }

        impl $builder {
            pub const fn new() -> Self {
                Self { $($field: $crate::Unset,)* __error: None, $($ofield: None,)* }
            }
        }

        impl $crate::typestate_builder!(@out [$($target)::+] $([$($outer)::+])?) {
            /// Starts a builder that accepts each value by name. Its `build` exists once every required property is
            /// set, and returns a `Result`, since a field can fail to parse.
            pub fn builder() -> $builder {
                $builder::new()
            }
        }

        impl ::core::default::Default for $builder {
            fn default() -> Self {
                Self::new()
            }
        }

        $crate::typestate_builder!(
            @required $builder [] [$($field $(($setter))? : $gen : $ty = $wire),*] [$($ofield),*]
        );

        #[allow(clippy::allow_attributes, unused_mut, reason = "a builder without optional values")]
        impl<$($gen),*> $builder<$($gen),*> {
            $($crate::typestate_builder!(@set_optional $(#[$oattr])* $ofield $(($osetter))? : $oty = $owire);)*
        }

        impl $builder<$($crate::Checked<$ty>),*> {
            /// Returns the value: the first one that did not parse, or a rule across fields that it breaks.
            pub fn build(
                self,
            ) -> Result<
                $crate::typestate_builder!(@out [$($target)::+] $([$($outer)::+])?),
                $crate::BuildError,
            > {
                if let Some(e) = self.__error {
                    return Err(e);
                }
                let value = $($target)::+ {
                    $($field: match self.$field.into_inner() {
                        Some(v) => v,
                        None => return Err($crate::BuildError::value($crate::Keyword::Required, String::new())),
                    },)*
                    $($ofield: match self.$ofield {
                        Some(v) => $crate::typestate_builder!(@wrap $($wrap)? v),
                        None => $crate::typestate_builder!(@start $($ostart)?),
                    },)*
                    $($xfield: $xstart,)*
                };
                $crate::typestate_builder!(@finish value $([$($outer)::+])?)
            }
        }
    };
    (@set_plain $(#[$a:meta])* $f:ident : $t:ty) => { $crate::typestate_builder!(@set_plain $(#[$a])* $f ($f) : $t); };
    (@set_plain $(#[$a:meta])* $f:ident ($s:ident) : $t:ty) => {
        $(#[$a])*
        pub fn $s(mut self, value: impl Into<$t>) -> Self {
            self.$f = Some(value.into());
            self
        }
    };
    (@set_optional $(#[$a:meta])* $f:ident : $t:ty = $w:literal) => {
        $crate::typestate_builder!(@set_optional $(#[$a])* $f ($f) : $t = $w);
    };
    (@set_optional $(#[$a:meta])* $f:ident ($s:ident) : $t:ty = $w:literal) => {
        $(#[$a])*
        pub fn $s(mut self, value: impl TryInto<$t, Error: ::core::fmt::Display>) -> Self {
            let (value, error) = $crate::__private::parse_unless_failed($w, value, self.__error.take());
            self.__error = error;
            self.$f = value.or(self.$f);
            self
        }
    };
    (@out [$($target:tt)*]) => { $($target)* };
    (@out [$($target:tt)*] [$($outer:tt)*]) => { $($outer)* };
    (@finish $value:ident) => { Ok($value) };
    (@finish $value:ident [$($outer:tt)*]) => { <$($outer)* as ::core::convert::TryFrom<_>>::try_from($value) };
    (@wrap some $v:ident) => { Some($v) };
    (@wrap $v:ident) => { Some($v) };
    (@start) => { None };
    (@start $start:expr) => { $start };
    (@wrap value $v:ident) => { $v };
    (@wrap nullable $v:ident) => { $crate::Nullable::Value($v) };
    (@required $builder:ident [$($bf:ident : $bg:ident),*] [] [$($of:ident),*]) => {};
    (@given $builder:ident [$($bf:ident : $bg:ident),*] [] [$($of:ident),*]) => {};
    // Four fields per step: a type with many required fields stays within the recursion limit.
    (
        @given $builder:ident [$($bf:ident : $bg:ident),*]
        [
            $f1:ident $(($s1:ident))? : $g1:ident : $t1:ty,
            $f2:ident $(($s2:ident))? : $g2:ident : $t2:ty,
            $f3:ident $(($s3:ident))? : $g3:ident : $t3:ty,
            $f4:ident $(($s4:ident))? : $g4:ident : $t4:ty $(, $af:ident $(($as:ident))? : $ag:ident : $at:ty)*
        ]
        [$($of:ident),*]
    ) => {
        $crate::typestate_builder!(
            @set_given $builder
            [$($bf : $bg,)*]
            [$f1 $(($s1))? : $g1 : $t1]
            [
                $f2 $(($s2))? : $g2 : $t2, $f3 $(($s3))? : $g3 : $t3, $f4 $(($s4))? : $g4 : $t4
                $(, $af $(($as))? : $ag : $at)*
            ]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @set_given $builder
            [$($bf : $bg,)* $f1 : $g1]
            [$f2 $(($s2))? : $g2 : $t2]
            [$f3 $(($s3))? : $g3 : $t3, $f4 $(($s4))? : $g4 : $t4 $(, $af $(($as))? : $ag : $at)*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @set_given $builder
            [$($bf : $bg,)* $f1 : $g1, $f2 : $g2]
            [$f3 $(($s3))? : $g3 : $t3]
            [$f4 $(($s4))? : $g4 : $t4 $(, $af $(($as))? : $ag : $at)*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @set_given $builder
            [$($bf : $bg,)* $f1 : $g1, $f2 : $g2, $f3 : $g3]
            [$f4 $(($s4))? : $g4 : $t4]
            [ $(, $af $(($as))? : $ag : $at)*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @given $builder
            [$($bf : $bg,)* $f1 : $g1, $f2 : $g2, $f3 : $g3, $f4 : $g4]
            [$($af $(($as))? : $ag : $at),*]
            [$($of),*]
        );
    };
    (
        @required $builder:ident [$($bf:ident : $bg:ident),*]
        [
            $f1:ident $(($s1:ident))? : $g1:ident : $t1:ty = $w1:literal,
            $f2:ident $(($s2:ident))? : $g2:ident : $t2:ty = $w2:literal,
            $f3:ident $(($s3:ident))? : $g3:ident : $t3:ty = $w3:literal,
            $f4:ident $(($s4:ident))? : $g4:ident : $t4:ty = $w4:literal
            $(, $af:ident $(($as:ident))? : $ag:ident : $at:ty = $aw:literal)*
        ]
        [$($of:ident),*]
    ) => {
        $crate::typestate_builder!(
            @set_required $builder
            [$($bf : $bg,)*]
            [$f1 $(($s1))? : $g1 : $t1 = $w1]
            [
                $f2 $(($s2))? : $g2 : $t2 = $w2,
                $f3 $(($s3))? : $g3 : $t3 = $w3,
                $f4 $(($s4))? : $g4 : $t4 = $w4 $(, $af $(($as))? : $ag : $at = $aw)*
            ]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @set_required $builder
            [$($bf : $bg,)* $f1 : $g1]
            [$f2 $(($s2))? : $g2 : $t2 = $w2]
            [$f3 $(($s3))? : $g3 : $t3 = $w3, $f4 $(($s4))? : $g4 : $t4 = $w4 $(, $af $(($as))? : $ag : $at = $aw)*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @set_required $builder
            [$($bf : $bg,)* $f1 : $g1, $f2 : $g2]
            [$f3 $(($s3))? : $g3 : $t3 = $w3]
            [$f4 $(($s4))? : $g4 : $t4 = $w4 $(, $af $(($as))? : $ag : $at = $aw)*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @set_required $builder
            [$($bf : $bg,)* $f1 : $g1, $f2 : $g2, $f3 : $g3]
            [$f4 $(($s4))? : $g4 : $t4 = $w4]
            [ $(, $af $(($as))? : $ag : $at = $aw)*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @required $builder
            [$($bf : $bg,)* $f1 : $g1, $f2 : $g2, $f3 : $g3, $f4 : $g4]
            [$($af $(($as))? : $ag : $at = $aw),*]
            [$($of),*]
        );
    };
    (
        @given $builder:ident [$($bf:ident : $bg:ident),*]
        [$f:ident $(($s:ident))? : $g:ident : $t:ty $(, $af:ident $(($as:ident))? : $ag:ident : $at:ty)*]
        [$($of:ident),*]
    ) => {
        $crate::typestate_builder!(
            @set_given $builder
            [$($bf : $bg),*]
            [$f $(($s))? : $g : $t]
            [$($af $(($as))? : $ag : $at),*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @given $builder [$($bf : $bg,)* $f : $g] [$($af $(($as))? : $ag : $at),*] [$($of),*]
        );
    };
    (
        @required $builder:ident [$($bf:ident : $bg:ident),*]
        [
            $f:ident $(($s:ident))? : $g:ident : $t:ty = $w:literal
            $(, $af:ident $(($as:ident))? : $ag:ident : $at:ty = $aw:literal)*
        ]
        [$($of:ident),*]
    ) => {
        $crate::typestate_builder!(
            @set_required $builder
            [$($bf : $bg),*]
            [$f $(($s))? : $g : $t = $w]
            [$($af $(($as))? : $ag : $at = $aw),*]
            [$($of),*]
        );
        $crate::typestate_builder!(
            @required $builder
            [$($bf : $bg,)* $f : $g]
            [$($af $(($as))? : $ag : $at = $aw),*]
            [$($of),*]
        );
    };
    (@set_given $builder:ident $bound:tt [$f:ident : $($rest:tt)*] $($after:tt)*) => {
        $crate::typestate_builder!(@set_given $builder $bound [$f ($f) : $($rest)*] $($after)*);
    };
    (
        @set_given $builder:ident [$($bf:ident : $bg:ident),* $(,)?]
        [$f:ident ($s:ident) : $g:ident : $t:ty]
        [$(,)? $($af:ident $(($as:ident))? : $ag:ident : $at:ty),*]
        [$($of:ident),*]
    ) => {
        impl<$($bg,)* $($ag,)*> $builder<$($bg,)* $crate::Unset, $($ag,)*> {
            pub fn $s(self, value: impl Into<$t>) -> $builder<$($bg,)* $crate::Set<$t>, $($ag,)*> {
                $builder {
                    $($bf: self.$bf,)*
                    $f: $crate::Set::new(value.into()),
                    $($af: self.$af,)*
                    $($of: self.$of,)*
                }
            }
        }
    };
    (@set_required $builder:ident $bound:tt [$f:ident : $($rest:tt)*] $($after:tt)*) => {
        $crate::typestate_builder!(@set_required $builder $bound [$f ($f) : $($rest)*] $($after)*);
    };
    (
        @set_required $builder:ident [$($bf:ident : $bg:ident),* $(,)?]
        [$f:ident ($s:ident) : $g:ident : $t:ty = $w:literal]
        [$(,)? $($af:ident $(($as:ident))? : $ag:ident : $at:ty = $aw:literal),*]
        [$($of:ident),*]
    ) => {
        impl<$($bg,)* $($ag,)*> $builder<$($bg,)* $crate::Unset, $($ag,)*> {
            pub fn $s(
                self,
                value: impl TryInto<$t, Error: ::core::fmt::Display>,
            ) -> $builder<$($bg,)* $crate::Checked<$t>, $($ag,)*> {
                let (value, error) = $crate::__private::parse_unless_failed($w, value, self.__error);
                $builder {
                    $($bf: self.$bf,)*
                    $f: $crate::Checked::new(value),
                    $($af: self.$af,)*
                    __error: error,
                    $($of: self.$of,)*
                }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    #![expect(unreachable_pub, reason = "`typestate_builder!` writes public items, here in a private module")]

    #[derive(Debug, PartialEq, Eq)]
    pub struct Pair {
        a: u8,
        b: u8,
        c: Option<u8>,
        d: u8,
    }

    crate::typestate_builder! {
        PairBuilder => Pair;
        required { a: A: u8 = "a", b (second): B: u8 = "b" }
        optional { c: u8 = "c" }
        fixed { d: 7 }
    }

    #[test]
    fn required_values_go_by_name_in_any_order() {
        let p = Pair::builder().second(2_i64).c(3_i64).a(1_i64).build();
        assert_eq!(p, Ok(Pair { a: 1, b: 2, c: Some(3), d: 7 }));
    }

    crate::typestate_builder! {
        plain PlainPairBuilder => PlainPair;
        required { a: A: String = "a" }
        optional { c (third): u8 = "c" => some, None }
        fixed {}
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct PlainPair {
        a: String,
        c: Option<u8>,
    }

    #[test]
    fn a_plain_builder_returns_the_value() {
        let p = PlainPair::builder().third(3).a("x").build();
        assert_eq!(p, PlainPair { a: "x".to_owned(), c: Some(3) });
    }

    #[test]
    fn the_first_value_that_does_not_convert_is_the_error() {
        let err = PairBuilder::new().a(300_i64).second(-1_i64).build().unwrap_err();
        assert!(err.to_string().starts_with("/a: "), "{err}");
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Nine {
        f0: u8,
        f1: u8,
        f2: u8,
        f3: u8,
        f4: u8,
        f5: u8,
        f6: u8,
        f7: u8,
        f8: u8,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct CheckedNine {
        f0: u8,
        f1: u8,
        f2: u8,
        f3: u8,
        f4: u8,
        f5: u8,
        f6: u8,
        f7: u8,
        f8: u8,
    }

    mod given {
        crate::typestate_builder! {
            plain NineBuilder => super::Nine;
            required {
                f0: A: u8 = "f0",
                f1: B: u8 = "f1",
                f2: C: u8 = "f2",
                f3: D: u8 = "f3",
                f4: E: u8 = "f4",
                f5: F: u8 = "f5",
                f6: G: u8 = "f6",
                f7: H: u8 = "f7",
                f8: I: u8 = "f8",
            }
            optional {}
            fixed {}
        }
    }

    mod required {
        crate::typestate_builder! {
            NineBuilder => super::CheckedNine;
            required {
                f0: A: u8 = "f0",
                f1: B: u8 = "f1",
                f2: C: u8 = "f2",
                f3: D: u8 = "f3",
                f4: E: u8 = "f4",
                f5: F: u8 = "f5",
                f6: G: u8 = "f6",
                f7: H: u8 = "f7",
                f8: I: u8 = "f8",
            }
            optional {}
            fixed {}
        }
    }

    /// Nine required values: two steps of four and one of one, each setter in any order.
    #[test]
    fn many_required_values_go_by_name_in_any_order() {
        let nine = Nine { f0: 0, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8 };
        let given = Nine::builder().f8(8).f3(3).f0(0).f5(5).f1(1).f7(7).f2(2).f6(6).f4(4).build();
        assert_eq!(given, nine);
        let required = CheckedNine::builder().f8(8).f3(3).f0(0).f5(5).f1(1).f7(7).f2(2).f6(6).f4(4).build();
        assert_eq!(required.ok(), Some(CheckedNine { f0: 0, f1: 1, f2: 2, f3: 3, f4: 4, f5: 5, f6: 6, f7: 7, f8: 8 }));
    }
}
