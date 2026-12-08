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
pub struct Undeclared<S>(u16, std::marker::PhantomData<S>);

impl<S> std::fmt::Debug for Undeclared<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.0, reason(self.0).unwrap_or_default())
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
        let code = code.as_u16();
        assert!(
            Self::allows(code),
            "the operation declares this status as a response of its own, or it is outside the range"
        );
        Self(code, std::marker::PhantomData)
    }

    /// Returns the code.
    #[must_use]
    pub const fn as_u16(self) -> u16 {
        self.0
    }
}

impl<S: StatusSet> TryFrom<u16> for Undeclared<S> {
    type Error = u16;
    fn try_from(code: u16) -> Result<Self, u16> {
        if reason(code).is_some() && Self::allows(code) { Ok(Self(code, std::marker::PhantomData)) } else { Err(code) }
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

/// Declares the constant of a registered status, under the name that `http::StatusCode` gives it.
macro_rules! status {
    ($name:ident) => {
        #[doc = concat!("[`http::StatusCode::", stringify!($name), "`].")]
        pub const $name: Self = Self::checked(http::StatusCode::$name);
    };
}

impl<S: StatusSet> Undeclared<S> {
    status!(CONTINUE);
    status!(SWITCHING_PROTOCOLS);
    status!(PROCESSING);
    status!(EARLY_HINTS);
    status!(OK);
    status!(CREATED);
    status!(ACCEPTED);
    status!(NON_AUTHORITATIVE_INFORMATION);
    status!(NO_CONTENT);
    status!(RESET_CONTENT);
    status!(PARTIAL_CONTENT);
    status!(MULTI_STATUS);
    status!(ALREADY_REPORTED);
    status!(IM_USED);
    status!(MULTIPLE_CHOICES);
    status!(MOVED_PERMANENTLY);
    status!(FOUND);
    status!(SEE_OTHER);
    status!(NOT_MODIFIED);
    status!(USE_PROXY);
    status!(TEMPORARY_REDIRECT);
    status!(PERMANENT_REDIRECT);
    status!(BAD_REQUEST);
    status!(UNAUTHORIZED);
    status!(PAYMENT_REQUIRED);
    status!(FORBIDDEN);
    status!(NOT_FOUND);
    status!(METHOD_NOT_ALLOWED);
    status!(NOT_ACCEPTABLE);
    status!(PROXY_AUTHENTICATION_REQUIRED);
    status!(REQUEST_TIMEOUT);
    status!(CONFLICT);
    status!(GONE);
    status!(LENGTH_REQUIRED);
    status!(PRECONDITION_FAILED);
    status!(PAYLOAD_TOO_LARGE);
    status!(URI_TOO_LONG);
    status!(UNSUPPORTED_MEDIA_TYPE);
    status!(RANGE_NOT_SATISFIABLE);
    status!(EXPECTATION_FAILED);
    status!(IM_A_TEAPOT);
    status!(MISDIRECTED_REQUEST);
    status!(UNPROCESSABLE_ENTITY);
    status!(LOCKED);
    status!(FAILED_DEPENDENCY);
    status!(TOO_EARLY);
    status!(UPGRADE_REQUIRED);
    status!(PRECONDITION_REQUIRED);
    status!(TOO_MANY_REQUESTS);
    status!(REQUEST_HEADER_FIELDS_TOO_LARGE);
    status!(UNAVAILABLE_FOR_LEGAL_REASONS);
    status!(INTERNAL_SERVER_ERROR);
    status!(NOT_IMPLEMENTED);
    status!(BAD_GATEWAY);
    status!(SERVICE_UNAVAILABLE);
    status!(GATEWAY_TIMEOUT);
    status!(HTTP_VERSION_NOT_SUPPORTED);
    status!(VARIANT_ALSO_NEGOTIATES);
    status!(INSUFFICIENT_STORAGE);
    status!(LOOP_DETECTED);
    status!(NOT_EXTENDED);
    status!(NETWORK_AUTHENTICATION_REQUIRED);
}
