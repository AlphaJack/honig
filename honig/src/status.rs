//! HTTP status codes (RFC 9110 section 15) beyond what `http::StatusCode` names: the ranges and classes that the
//! runtime and the generator decide on.

use std::ops::Range;

/// The statuses that turn a request away for what it carries (RFC 9110 section 15.5).
///
/// That is a bad request, method, length, precondition, size, URI, media type, range or expectation and unprocessable
/// content.
pub const REFUSALS: [std::ops::RangeInclusive<u16>; 3] = [400..=400, 405..=417, 422..=422];
/// The statuses a response other than an informational one may have.
pub const FINAL: Range<u16> = 200..600;
/// The codes of one class: `4XX` is 400 to 499.
pub const CLASS: u16 = 100;

/// Returns the status that the code field of an error body names. A number that is no status is `500`.
#[must_use]
pub fn status_of(code: impl TryInto<u16>) -> http::StatusCode {
    code.try_into()
        .ok()
        .and_then(|c| http::StatusCode::from_u16(c).ok())
        .unwrap_or(http::StatusCode::INTERNAL_SERVER_ERROR)
}

/// Returns the reason phrase of a registered status as the `http` crate spells it. The generator derives the names of
/// response variants from it (`404` is `NotFound`).
#[must_use]
#[inline]
pub fn reason(code: u16) -> Option<&'static str> {
    http::StatusCode::from_u16(code).ok()?.canonical_reason()
}

/// The phrases of the status classes `1XX` to `5XX` by their first digit.
pub const CLASSES: &[(u16, &str)] =
    &[(1, "Informational"), (2, "Successful"), (3, "Redirection"), (4, "Client Error"), (5, "Server Error")];

/// Returns the phrase of a status class by its first digit.
#[must_use]
pub fn class(digit: u16) -> Option<&'static str> {
    CLASSES.iter().find(|(c, _)| *c == digit).map(|(_, phrase)| *phrase)
}

/// The codes that a range or `default` response stands for.
///
/// That is its class, or every final status for `default`, without the codes that other responses of its operation
/// declare. Generated code implements it for each such response.
pub trait StatusSet {
    /// The first digit of the class of a range response (`4` for `4XX`). `None` for `default`: every final status.
    const CLASS: Option<u16> = None;
    /// The codes that other responses of the operation declare.
    const DECLARED: &'static [u16];
    /// The classes that range responses of the operation declare, for `default`.
    const DECLARED_CLASSES: &'static [u16] = &[];
}

/// The status of a range or `default` response: a registered code of its [`StatusSet`].
///
/// A code that another response of the operation declares has no value, so a handler cannot send a status that a
/// client decodes as another response. Naming one is a compile error:
///
/// ```compile_fail
/// #[derive(Clone, Copy, PartialEq, Eq, Hash)]
/// struct Default;
/// impl honig::__private::StatusSet for Default {
///     const DECLARED: &'static [u16] = &[200];
/// }
/// let _ = honig::Undeclared::<Default>::OK;
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Undeclared<S>(http::StatusCode, std::marker::PhantomData<S>);

impl<S> std::fmt::Debug for Undeclared<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.0.as_u16(), self.0.canonical_reason().unwrap_or_default())
    }
}

impl<S: StatusSet> Undeclared<S> {
    /// Returns whether `code` is in the set: in its class and declared by no other response.
    const fn allows(code: u16) -> bool {
        let in_class = match S::CLASS {
            Some(digit) => code / CLASS == digit,
            None => code >= FINAL.start && code < FINAL.end,
        };
        in_class && !contains(S::DECLARED, code) && !contains(S::DECLARED_CLASSES, code / CLASS)
    }

    /// Returns `code` as a status of the set. A code outside it fails the build where a constant names it.
    const fn checked(code: http::StatusCode) -> Self {
        assert!(
            Self::allows(code.as_u16()),
            "the operation declares this status as a response of its own, or it is outside the range"
        );
        Self(code, std::marker::PhantomData)
    }

    /// Returns the code.
    #[must_use]
    pub const fn as_u16(self) -> u16 {
        self.0.as_u16()
    }

    /// Returns the status.
    #[must_use]
    pub const fn status_code(self) -> http::StatusCode {
        self.0
    }
}

impl<S: StatusSet> TryFrom<u16> for Undeclared<S> {
    type Error = u16;
    fn try_from(code: u16) -> Result<Self, u16> {
        match http::StatusCode::from_u16(code) {
            Ok(status) if status.canonical_reason().is_some() && Self::allows(code) => {
                Ok(Self(status, std::marker::PhantomData))
            }
            _ => Err(code),
        }
    }
}

/// Returns whether `items` holds `item`, in a `const fn`.
const fn contains(items: &[u16], item: u16) -> bool {
    let mut i = 0;
    while i < items.len() {
        if items[i] == item {
            return true;
        }
        i += 1;
    }
    false
}

/// Declares the constant of each registered status in [`Undeclared`] and [`REGISTERED`], under the name that
/// `http::StatusCode` gives it.
macro_rules! registered {
    ($($name:ident)*) => {
        impl<S: StatusSet> Undeclared<S> {
            $(
                #[doc = concat!("[`http::StatusCode::", stringify!($name), "`].")]
                pub const $name: Self = Self::checked(http::StatusCode::$name);
            )*
        }

        /// Each registered status with the name of its `http::StatusCode` constant.
        pub const REGISTERED: &[(u16, &str)] = &[$((http::StatusCode::$name.as_u16(), stringify!($name))),*];
    };
}

registered! {
    CONTINUE
    SWITCHING_PROTOCOLS
    PROCESSING
    EARLY_HINTS
    OK
    CREATED
    ACCEPTED
    NON_AUTHORITATIVE_INFORMATION
    NO_CONTENT
    RESET_CONTENT
    PARTIAL_CONTENT
    MULTI_STATUS
    ALREADY_REPORTED
    IM_USED
    MULTIPLE_CHOICES
    MOVED_PERMANENTLY
    FOUND
    SEE_OTHER
    NOT_MODIFIED
    USE_PROXY
    TEMPORARY_REDIRECT
    PERMANENT_REDIRECT
    BAD_REQUEST
    UNAUTHORIZED
    PAYMENT_REQUIRED
    FORBIDDEN
    NOT_FOUND
    METHOD_NOT_ALLOWED
    NOT_ACCEPTABLE
    PROXY_AUTHENTICATION_REQUIRED
    REQUEST_TIMEOUT
    CONFLICT
    GONE
    LENGTH_REQUIRED
    PRECONDITION_FAILED
    PAYLOAD_TOO_LARGE
    URI_TOO_LONG
    UNSUPPORTED_MEDIA_TYPE
    RANGE_NOT_SATISFIABLE
    EXPECTATION_FAILED
    IM_A_TEAPOT
    MISDIRECTED_REQUEST
    UNPROCESSABLE_ENTITY
    LOCKED
    FAILED_DEPENDENCY
    TOO_EARLY
    UPGRADE_REQUIRED
    PRECONDITION_REQUIRED
    TOO_MANY_REQUESTS
    REQUEST_HEADER_FIELDS_TOO_LARGE
    UNAVAILABLE_FOR_LEGAL_REASONS
    INTERNAL_SERVER_ERROR
    NOT_IMPLEMENTED
    BAD_GATEWAY
    SERVICE_UNAVAILABLE
    GATEWAY_TIMEOUT
    HTTP_VERSION_NOT_SUPPORTED
    VARIANT_ALSO_NEGOTIATES
    INSUFFICIENT_STORAGE
    LOOP_DETECTED
    NOT_EXTENDED
    NETWORK_AUTHENTICATION_REQUIRED
}

#[cfg(test)]
mod tests {
    use super::{StatusSet, Undeclared};

    /// `default` beside `200` and `4XX`.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    struct Other;

    impl StatusSet for Other {
        const DECLARED: &'static [u16] = &[200];
        const DECLARED_CLASSES: &'static [u16] = &[4];
    }

    /// `4XX` beside `404`.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    struct ClientErrors;

    impl StatusSet for ClientErrors {
        const CLASS: Option<u16> = Some(4);
        const DECLARED: &'static [u16] = &[404];
    }

    /// `default` is every final status that no other response declares, alone or by its class.
    #[test]
    fn default_takes_the_final_statuses_left() {
        for (code, allowed) in [(201, true), (599, true), (200, false), (422, false), (103, false), (600, false)] {
            assert_eq!(Undeclared::<Other>::allows(code), allowed, "{code}");
        }
    }

    /// A range takes the statuses of its class that no other response declares.
    #[test]
    fn a_range_takes_its_class_left() {
        for (code, allowed) in [(400, true), (404, false), (500, false)] {
            assert_eq!(Undeclared::<ClientErrors>::allows(code), allowed, "{code}");
        }
    }

    /// Only a registered status of the set converts.
    #[test]
    fn only_a_registered_status_of_the_set_converts() {
        assert_eq!(Undeclared::<Other>::try_from(201).map(Undeclared::as_u16), Ok(201));
        assert_eq!(Undeclared::<Other>::try_from(200).map(Undeclared::as_u16), Err(200), "declared");
        assert_eq!(Undeclared::<Other>::try_from(299).map(Undeclared::as_u16), Err(299), "not registered");
    }
}
