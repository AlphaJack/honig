//! The trait impls that every generated string or integer enum, and every checked newtype of one base, shares.
//! Generated code calls them as `::honig::str_enum_impls!(Name)`: the module contains no copy of them.

/// The impls that every generated type of one kind shares, written once here.
#[doc(hidden)]
#[macro_export]
macro_rules! str_enum_impls {
    ($n:ident { $($v:ident => $w:literal),* $(,)? }) => {
        impl $n {
            #[must_use]
            pub const fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$v => $w,)*
                }
            }
        }
        impl TryFrom<&str> for $n {
            type Error = $crate::BuildError;
            fn try_from(s: &str) -> Result<Self, $crate::BuildError> {
                match s {
                    $($w => Ok(Self::$v),)*
                    _ => {
                        // A static, so an enum of thousands of values puts no array on the stack.
                        static VALUES: &[&str] = &[$($w),*];
                        Err($crate::__private::not_one_of(VALUES))
                    }
                }
            }
        }
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
        impl AsRef<str> for $n {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
        impl From<$n> for String {
            fn from(value: $n) -> Self {
                value.as_str().to_owned()
            }
        }
        impl std::str::FromStr for $n {
            type Err = $crate::BuildError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::try_from(s)
            }
        }
        impl ::serde::Serialize for $n {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                $crate::__private::decode_str(d, |s| Self::try_from(s))
            }
        }
    };
}

/// The impls that every generated type of one kind shares, written once here.
#[doc(hidden)]
#[macro_export]
macro_rules! int_enum_impls {
    ($n:ident) => {
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.value())
            }
        }
        impl ::serde::Serialize for $n {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_i64(self.value())
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = <i64 as ::serde::Deserialize>::deserialize(d)?;
                Self::try_from(v).map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// The impls that every generated type of one kind shares, written once here.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_str_impls {
    ($n:ident) => {
        impl $n {
            /// Returns the text, which meets every constraint of its schema. It also compares with a `&str`.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
            /// Returns the text and gives up the check.
            #[must_use]
            pub fn into_inner(self) -> String {
                self.0.into()
            }
        }
        impl TryFrom<&str> for $n {
            type Error = $crate::BuildError;
            fn try_from(value: &str) -> Result<Self, $crate::BuildError> {
                Self::try_from(value.to_owned())
            }
        }
        impl std::str::FromStr for $n {
            type Err = $crate::BuildError;
            fn from_str(s: &str) -> Result<Self, $crate::BuildError> {
                Self::try_from(s)
            }
        }
        impl AsRef<str> for $n {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl PartialEq<str> for $n {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }
        impl PartialEq<&str> for $n {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }
        impl From<$n> for String {
            fn from(value: $n) -> Self {
                value.0.into()
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <String as ::serde::Deserialize>::deserialize(d)?;
                Self::try_from(s).map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// The impls that every generated type of one kind shares, written once here.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_num_impls {
    ($n:ident, $t:ty, usize) => {
        $crate::checked_num_impls!($n, $t);
        impl From<$n> for usize {
            /// Returns the number as a count: its schema bounds it from 0 to `u16::MAX`, which every `usize` holds.
            fn from(value: $n) -> Self {
                value.0 as Self
            }
        }
    };
    ($n:ident, $t:ty) => {
        impl $n {
            /// Returns the number, which meets every constraint of its schema. It also compares with a number.
            #[must_use]
            pub const fn get(self) -> $t {
                self.0
            }
        }
        impl AsRef<$t> for $n {
            fn as_ref(&self) -> &$t {
                &self.0
            }
        }
        impl std::str::FromStr for $n {
            type Err = $crate::BuildError;
            fn from_str(s: &str) -> Result<Self, $crate::BuildError> {
                let v: $t = s.parse().map_err(|e| $crate::BuildError::value($crate::Keyword::Type, format!("{e}")))?;
                Self::try_from(v)
            }
        }
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                std::fmt::Display::fmt(&self.0, f)
            }
        }
        impl PartialEq<$t> for $n {
            fn eq(&self, other: &$t) -> bool {
                self.0 == *other
            }
        }
        impl PartialOrd<$t> for $n {
            fn partial_cmp(&self, other: &$t) -> Option<std::cmp::Ordering> {
                self.0.partial_cmp(other)
            }
        }
        impl From<$n> for $t {
            fn from(value: $n) -> Self {
                value.0
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = <$t as ::serde::Deserialize>::deserialize(d)?;
                Self::try_from(v).map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// The impls that every generated type of one kind shares, written once here.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_impls {
    ($n:ident, $t:ty) => {
        impl $n {
            #[must_use]
            pub fn into_inner(self) -> $t {
                self.0
            }
        }
        impl AsRef<$t> for $n {
            fn as_ref(&self) -> &$t {
                &self.0
            }
        }
        impl From<$n> for $t {
            fn from(value: $n) -> Self {
                value.0
            }
        }
    };
}

/// The impls that every generated type of one kind shares, written once here.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_decimal_impls {
    ($n:ident, $t:ty) => {
        impl $n {
            #[must_use]
            pub fn into_inner(self) -> $t {
                self.0
            }
        }
        impl AsRef<$t> for $n {
            fn as_ref(&self) -> &$t {
                &self.0
            }
        }
        impl std::str::FromStr for $n {
            type Err = $crate::BuildError;
            fn from_str(s: &str) -> Result<Self, $crate::BuildError> {
                let v: $t = s.parse().map_err(|e| $crate::BuildError::value($crate::Keyword::Type, format!("{e}")))?;
                Self::try_from(v)
            }
        }
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                std::fmt::Display::fmt(&self.0, f)
            }
        }
        impl From<$n> for $t {
            fn from(value: $n) -> Self {
                value.0
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = <$t as ::serde::Deserialize>::deserialize(d)?;
                Self::try_from(v).map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// The impls that every constant shares: it encodes to its one value, `$n::value()` or `$n::VALUE`, and decodes
/// only it.
#[doc(hidden)]
#[macro_export]
macro_rules! const_impls {
    ($n:ident) => {
        impl ::serde::Serialize for $n {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                ::serde::Serialize::serialize(Self::value(), s)
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                $crate::__private::expect_const(d, Self::value()).map(|()| Self)
            }
        }
    };
    ($n:ident, VALUE) => {
        impl ::serde::Serialize for $n {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                ::serde::Serialize::serialize(&Self::VALUE, s)
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                $crate::__private::expect_const(d, &::serde_json::Value::from(Self::VALUE)).map(|()| Self)
            }
        }
    };
}

/// `Default` of a type whose `new()` takes no argument: that value.
#[doc(hidden)]
#[macro_export]
macro_rules! default_from_new {
    ($n:ident) => {
        impl Default for $n {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}

/// The `Response` of an operation and, when it declares a success and a failure, its `ErrorResponse` and `into_result`.
/// `Response` is the variants of its own block, then those of `ErrorResponse`, each written once. A variant carries
/// `#[status(StatusCode)]` unless its `status` field carries it, and `#[show_body]` when its text ends with its body.
/// `into_result` is given with the arms of the successes: each failure moves into `ErrorResponse`.
#[doc(hidden)]
#[macro_export]
macro_rules! responses {
    // One variant: its `Display` arm, its `status` arm, its arm in `into_result` and its definition.
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* #[status($c:expr)] $v:ident, $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v => format_args!(concat!("status {} (", stringify!($v), ")"), $c.as_u16()),]
            [$($s)* Self::$v => $c,]
            [$($i)* Self::$v => Err(ErrorResponse::$v),]
            [$($e)* $(#[doc = $doc])* $v,] $($rest)*);
    };
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* #[status($c:expr)] #[show_body] $v:ident($t:ty $(,)?), $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v(body) => format_args!(
                concat!("status {} (", stringify!($v), "): {}"), $c.as_u16(), $crate::__private::JsonText(body)
            ),]
            [$($s)* Self::$v(..) => $c,]
            [$($i)* Self::$v(body) => Err(ErrorResponse::$v(body)),]
            [$($e)* $(#[doc = $doc])* $v($t),] $($rest)*);
    };
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* #[status($c:expr)] $v:ident($t:ty $(,)?), $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v(..) => format_args!(concat!("status {} (", stringify!($v), ")"), $c.as_u16()),]
            [$($s)* Self::$v(..) => $c,]
            [$($i)* Self::$v(body) => Err(ErrorResponse::$v(body)),]
            [$($e)* $(#[doc = $doc])* $v($t),] $($rest)*);
    };
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* #[status($c:expr)] #[show_body]
        $v:ident { $($(#[$fa:meta])* $f:ident: $ft:ty),* $(,)? }, $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v { body, .. } => format_args!(
                concat!("status {} (", stringify!($v), "): {}"), $c.as_u16(), $crate::__private::JsonText(body)
            ),]
            [$($s)* Self::$v { .. } => $c,]
            [$($i)* Self::$v { $($f),* } => Err(ErrorResponse::$v { $($f),* }),]
            [$($e)* $(#[doc = $doc])* $v { $($(#[$fa])* $f: $ft),* },] $($rest)*);
    };
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* #[status($c:expr)]
        $v:ident { $($(#[$fa:meta])* $f:ident: $ft:ty),* $(,)? }, $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v { .. } => format_args!(concat!("status {} (", stringify!($v), ")"), $c.as_u16()),]
            [$($s)* Self::$v { .. } => $c,]
            [$($i)* Self::$v { $($f),* } => Err(ErrorResponse::$v { $($f),* }),]
            [$($e)* $(#[doc = $doc])* $v { $($(#[$fa])* $f: $ft),* },] $($rest)*);
    };
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* #[show_body]
        $v:ident { $($(#[$fa:meta])* $f:ident: $ft:ty),* $(,)? }, $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v { status, body, .. } => format_args!(
                concat!("status {} (", stringify!($v), "): {}"), status.as_u16(), $crate::__private::JsonText(body)
            ),]
            [$($s)* Self::$v { status, .. } => status.status_code(),]
            [$($i)* Self::$v { $($f),* } => Err(ErrorResponse::$v { $($f),* }),]
            [$($e)* $(#[doc = $doc])* $v { $($(#[$fa])* $f: $ft),* },] $($rest)*);
    };
    (@v $phase:ident $ctx:tt [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]
        $(#[doc = $doc:expr])* $v:ident { $($(#[$fa:meta])* $f:ident: $ft:ty),* $(,)? }, $($rest:tt)*) => {
        $crate::responses!(@v $phase $ctx
            [$($d)* Self::$v { status, .. } => format_args!(
                concat!("status {} (", stringify!($v), ")"), status.as_u16()
            ),]
            [$($s)* Self::$v { status, .. } => status.status_code(),]
            [$($i)* Self::$v { $($f),* } => Err(ErrorResponse::$v { $($f),* }),]
            [$($e)* $(#[doc = $doc])* $v { $($(#[$fa])* $f: $ft),* },] $($rest)*);
    };
    // The successes are done: the failures follow when there are any.
    (@v ok [[$($r:tt)*]
        $(#[$em:meta])* $ev:vis enum ErrorResponse { $($err:tt)* }
        impl Response {
            $(#[$im:meta])* $fv:vis fn into_result(self $(,)?) -> Result<$ok:ty, ErrorResponse $(,)?> {
                match self { $($arm:tt)* }
            }
            $($more:item)*
        }]
        [$($d:tt)*] [$($_s:tt)*] [$($_i:tt)*] [$($e:tt)*]) => {
        $crate::responses!(@v err
            [[$($r)*] [$($d)*] [$($e)*] [$(#[$em])* $ev] [$(#[$im])* $fv] [$ok] [$($arm)*] [$($more)*]]
            [] [] [] [] $($err)*);
    };
    (@v ok [[$($r:tt)*]] [$($d:tt)*] [$($_s:tt)*] [$($_i:tt)*] [$($e:tt)*]) => {
        $($r)* enum Response { $($e)* }
        $crate::response_error!(Response { $($d)* });
    };
    (@v err [[$($r:tt)*] [$($od:tt)*] [$($oe:tt)*] [$($em:tt)*] [$($im:tt)*] [$ok:ty] [$($arm:tt)*] [$($more:tt)*]]
        [$($d:tt)*] [$($s:tt)*] [$($i:tt)*] [$($e:tt)*]) => {
        $($r)* enum Response { $($oe)* $($e)* }
        $($em)* enum ErrorResponse { $($e)* }
        $crate::response_error!(Response { $($od)* $($d)* });
        $crate::response_error!(ErrorResponse { $($d)* });
        $crate::error_status!(ErrorResponse { $($s)* });
        impl Response {
            $($im)* fn into_result(self) -> Result<$ok, ErrorResponse> { match self { $($arm)* $($i)* } }
            $($more)*
        }
    };
    ($(#[$r:meta])* $rv:vis enum Response { $($ok:tt)* } $($tail:tt)*) => {
        $crate::responses!(@v ok [[$(#[$r])* $rv] $($tail)*] [] [] [] [] $($ok)*);
    };
}

/// `Display` and `Error` of an operation's response: each variant written as its text, so that `?` takes it into any
/// error type.
#[doc(hidden)]
#[macro_export]
macro_rules! response_error {
    ($n:ident { $($pat:pat => $text:expr,)* }) => {
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    $($pat => std::fmt::Display::fmt(&$text, f),)*
                }
            }
        }
        impl std::error::Error for $n {}
    };
}

/// `status` of the error answers of an operation, and their conversion into `ClientError::ErrorResponse`: each variant
/// with its status.
#[doc(hidden)]
#[macro_export]
macro_rules! error_status {
    ($n:ident { $($pat:pat => $code:expr,)* }) => {
        impl $n {
            /// Returns the status of the answer.
            #[must_use]
            pub fn status(&self) -> $crate::http::StatusCode {
                match self {
                    $($pat => $code,)*
                }
            }
        }
        impl From<$n> for $crate::ClientError {
            fn from(e: $n) -> Self {
                Self::ErrorResponse { status: e.status(), response: Box::new(e) }
            }
        }
    };
}

/// The impls of a value sent as JSON text inside a string: it writes its JSON and parses it back.
#[doc(hidden)]
#[macro_export]
macro_rules! json_text_impls {
    ($n:ident) => {
        impl ::serde::Serialize for $n {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let text = ::serde_json::to_string(&self.0).map_err(::serde::ser::Error::custom)?;
                s.serialize_str(&text)
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = <String as ::serde::Deserialize>::deserialize(d)?;
                $crate::__private::json_text(&text).map(Self).map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// `Deserialize` of a union told apart by a property, through [`TaggedUnion`](crate::__private::TaggedUnion): each
/// tag decodes as its variant, `as` a `Holds` when a library checks its text. A tag that no arm lists is the variant
/// after `_ =>`, or `Other`, or else an error. `Some(_) => Other` keeps an unknown tag as `Other` and fails a missing one.
#[doc(hidden)]
#[macro_export]
macro_rules! tagged_deserialize {
    (
        $n:ident $keyword:ident $property:literal { $($($tag:literal)|+ => $v:ident $(as $h:ty)?),* $(,)? }
        $(Some(_) => $added:ident)? $(_ => $fallback:ident $(as $fh:ty)?)?
    ) => {
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                $crate::__private::tagged::<D, Self>(d)
            }
        }
        impl<'de> $crate::__private::TaggedUnion<'de> for $n {
            const TAG: &'static str = $property;
            fn knows(tag: &str) -> bool {
                match tag {
                    $($($tag)|+ => true,)*
                    _ => false,
                }
            }
            fn from_tag<D: ::serde::Deserializer<'de>>(tag: &str, d: D) -> Result<Self, D::Error> {
                match tag {
                    $($($tag)|+ => $crate::tagged_deserialize!(@read d $v $($h)?),)*
                    _ => {
                        drop(d);
                        Err($crate::__private::fail($crate::Keyword::$keyword, "unknown discriminator"))
                    }
                }
            }
            fn from_content(v: $crate::__private::Content<'de>) -> Result<Self, ::serde_json::Error> {
                // The tag borrows `v`: pick the decoder first, then hand it `v`.
                let decode: fn($crate::__private::Content<'de>) -> Result<Self, ::serde_json::Error> =
                    match v.tag($property).as_deref() {
                        $($(Some($tag))|+ => |v| $crate::tagged_deserialize!(@decode v $v $($h)?),)*
                        $(Some(_) => |v| Ok(Self::$added(v.into_value())),)?
                        _ => |v| $crate::tagged_deserialize!(@fallback v $keyword $($fallback $($fh)?)?),
                    };
                decode(v)
            }
        }
    };
    (@read $d:ident $v:ident) => {
        ::serde::Deserialize::deserialize($d).map(Self::$v)
    };
    (@read $d:ident $v:ident $h:ty) => {
        $crate::__private::formats::read::<_, _, $h>($d).map(Self::$v)
    };
    (@decode $c:ident $v:ident) => {
        $c.decode_into(Self::$v)
    };
    (@decode $c:ident $v:ident $h:ty) => {
        $c.decode_into(|x: $crate::__private::formats::Validated<_, $h>| Self::$v(x.into_inner()))
    };
    (@fallback $c:ident $keyword:ident) => {{
        drop($c);
        Err($crate::__private::fail($crate::Keyword::$keyword, "matches no variant"))
    }};
    (@fallback $c:ident $keyword:ident Other) => {
        Ok(Self::Other($c.into_value()))
    };
    (@fallback $c:ident $keyword:ident $v:ident $($h:ty)?) => {
        $crate::tagged_deserialize!(@decode $c $v $($h)?)
    };
}

/// `TryFrom` and `Deserialize` of a checked text of a format (`$base`, a `Formatted`): `$checker::check_text` runs the
/// length and the pattern. Decoding runs them on the text before the format, so a text that breaks both reports its
/// length or pattern.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_text {
    ($n:ident, $base:ty, $checker:ident) => {
        impl $n {
            /// Returns the text, which meets every constraint of its schema.
            #[must_use]
            pub fn as_str(&self) -> &str {
                self.0.as_str()
            }
        }
        impl TryFrom<$base> for $n {
            type Error = $crate::BuildError;
            fn try_from(value: $base) -> Result<Self, $crate::BuildError> {
                $checker::check_text(value.as_str()).map(|()| Self(value))
            }
        }
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = <String as ::serde::Deserialize>::deserialize(d)?;
                $checker::check_text(&text).map_err(::serde::de::Error::custom)?;
                <$base>::try_from(text).map(Self).map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// `Deserialize` of a checked type of `$base`: the value decodes as its base, then its checks run. With `read $h`, the
/// base decodes the text of its library formats checked through `$h`. With `once`, the JSON value is read once: the
/// value decodes from it and the checks use it, with the members that the base does not declare.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_deserialize {
    ($n:ident, $base:ty) => {
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let value = <$base as ::serde::Deserialize>::deserialize(d)?;
                Self::try_from(value).map_err(::serde::de::Error::custom)
            }
        }
    };
    ($n:ident, $base:ty, read $h:ty) => {
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let value = $crate::__private::formats::read::<_, $base, $h>(d)?;
                Self::try_from(value).map_err(::serde::de::Error::custom)
            }
        }
    };
    ($n:ident, $base:ty, once) => {
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let (value, json) = $crate::__private::read_once::<_, $base>(d)?;
                match json {
                    Some(json) => Self::checked(value, &json),
                    None => Self::try_from(value),
                }
                .map_err(::serde::de::Error::custom)
            }
        }
    };
}

/// `TryFrom<$base>` of a checked type whose checks use the value as JSON: the value written out once, then
/// `$n::checked` on it.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_json {
    ($n:ident, $base:ty) => {
        impl TryFrom<$base> for $n {
            type Error = $crate::BuildError;
            fn try_from(value: $base) -> Result<Self, $crate::BuildError> {
                let json = $crate::__private::to_value(&value)
                    .map_err(|e| $crate::BuildError::value($crate::Keyword::Type, e.to_string()))?;
                Self::checked(value, &$crate::__private::Content::of(&json))
            }
        }
    };
}

/// The checks of a checked type that has the base and the keywords of `$first`, an earlier one: `$first` runs them.
/// With `json`, its `checked` as well.
#[doc(hidden)]
#[macro_export]
macro_rules! checked_twin {
    ($n:ident, $first:ident, $base:ty) => {
        impl TryFrom<$base> for $n {
            type Error = $crate::BuildError;
            fn try_from(value: $base) -> Result<Self, $crate::BuildError> {
                $first::try_from(value).map(|v| Self(v.0))
            }
        }
    };
    ($n:ident, $first:ident, $base:ty, json) => {
        impl $n {
            fn checked(value: $base, json: &$crate::__private::Content<'_>) -> Result<Self, $crate::BuildError> {
                $first::checked(value, json).map(|v| Self(v.0))
            }
        }
        $crate::checked_json!($n, $base);
    };
}

/// `Serialize` of a union: each variant as its value. Each variant after the property name is an object that gets the
/// property with its tag put in.
#[doc(hidden)]
#[macro_export]
macro_rules! union_serialize {
    ($n:ident { $($v:ident),* $(,)? } $($property:literal { $($t:ident => $tag:literal),* $(,)? })?) => {
        impl ::serde::Serialize for $n {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                match self {
                    $(Self::$v(v) => ::serde::Serialize::serialize(v, s),)*
                    $($(Self::$t(v) => $crate::__private::serialize_tagged(v, $property, $tag, s),)*)?
                }
            }
        }
    };
}

/// `Deserialize` of a union told apart by the JSON kind of its value: each kind decodes as its variant. A kind that no
/// variant takes is `Other`, or `none` of them: an error.
#[doc(hidden)]
#[macro_export]
macro_rules! by_kind_deserialize {
    ($n:ident $keyword:ident { $($($k:ident)|+ => $v:ident),* $(,)? } $(; $($r:ident)|+ => $fallback:ident)?) => {
        impl<'de> ::serde::Deserialize<'de> for $n {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = <$crate::__private::Content<'de> as ::serde::Deserialize>::deserialize(d)?;
                match v.kind() {
                    $($($crate::__private::Kind::$k)|+ => v.decode_into(Self::$v),)*
                    $($($crate::__private::Kind::$r)|+ => $crate::by_kind_deserialize!(@rest v $keyword $fallback),)?
                }
            }
        }
    };
    (@rest $v:ident $keyword:ident Other) => {
        Ok(Self::Other($v.into_value()))
    };
    (@rest $v:ident $keyword:ident none) => {
        Err($crate::__private::fail($crate::Keyword::$keyword, "matches no variant"))
    };
}
