//! The string formats that a well-known type parses.

/// A string `format` with a well-known type of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Format {
    /// `format: uuid`.
    Uuid,
    /// `format: date-time` (RFC 3339).
    DateTime,
    /// `format: date` (`YYYY-MM-DD`).
    Date,
    /// `format: ipv4`: `std::net::Ipv4Addr`.
    Ipv4,
    /// `format: ipv6`: `std::net::Ipv6Addr`.
    Ipv6,
    /// `format: time` (RFC 3339 `full-time`).
    Time,
    /// `contentEncoding: base64url`: bytes sent in the URL-safe alphabet.
    Base64Url,
    /// `format: char`: one character.
    Char,
    /// `format: date-time-local` (RFC 3339 without an offset).
    DateTimeLocal,
    /// `format: time-local` (RFC 3339 time without an offset).
    TimeLocal,
    /// `format: uri` (absolute).
    Uri,
    /// `format: ipv4-cidr`.
    Ipv4Cidr,
    /// `format: ipv6-cidr`.
    Ipv6Cidr,
    /// `{type: string, format: decimal}`: a `String` that keeps every digit and is checked as a decimal.
    /// `rust_decimal` stores 28 significant digits and `decimal` has no limit. So no library type fits it.
    Decimal,
    /// `{type: string, format: decimal128}`: text checked as a decimal that IEEE 754 decimal128 represents exactly.
    /// That is at most 34 significant digits within its exponent range.
    Decimal128,
    /// `format: email` (RFC 5321 Mailbox): `runtime::EmailStr` (Honig's `idn` feature).
    Email,
    /// `format: idn-email` (RFC 6531 with UTF-8 allowed): `runtime::IdnEmailStr`.
    IdnEmail,
    /// `format: hostname` (RFC 1123; punycode labels must decode): `runtime::HostnameStr`.
    Hostname,
    /// `format: idn-hostname` (IDNA2008): `runtime::IdnHostnameStr`.
    IdnHostname,
    /// `format: http-date` (RFC 9110 section 5.6.7): a `String` checked as one of the three forms.
    HttpDate,
    /// `format: duration` (RFC 3339 Appendix A): a `String` checked as an ISO 8601 duration.
    Duration,
    /// `format: uri-reference` (RFC 3986): a URI or a relative reference.
    UriReference,
    /// `format: iri` (RFC 3987): a URI that may contain non-ASCII characters.
    Iri,
    /// `format: iri-reference` (RFC 3987).
    IriReference,
    /// `format: json-pointer` (RFC 6901).
    JsonPointer,
    /// `format: relative-json-pointer`.
    RelativeJsonPointer,
    /// `format: regex`: an ECMA-262 regular expression (Honig's `pattern` feature).
    Regex,
    /// `format: uri-template` (RFC 6570).
    UriTemplate,
}

impl Format {
    /// Every format to look one up by its name.
    pub(crate) const ALL: [Self; 28] = [
        Self::Uuid,
        Self::DateTime,
        Self::Date,
        Self::Ipv4,
        Self::Ipv6,
        Self::Time,
        Self::Base64Url,
        Self::Decimal,
        Self::Char,
        Self::DateTimeLocal,
        Self::TimeLocal,
        Self::Uri,
        Self::Ipv4Cidr,
        Self::Ipv6Cidr,
        Self::Email,
        Self::IdnEmail,
        Self::Hostname,
        Self::IdnHostname,
        Self::HttpDate,
        Self::Duration,
        Self::UriReference,
        Self::Iri,
        Self::IriReference,
        Self::JsonPointer,
        Self::RelativeJsonPointer,
        Self::Regex,
        Self::UriTemplate,
        Self::Decimal128,
    ];

    /// Returns the marker in `runtime::formats::format` that checks its text. `None` for a format whose type accepts
    /// only valid values: the standard library's addresses, a character, base64url bytes and `runtime::FullTime`.
    #[must_use]
    pub(crate) const fn marker(self) -> Option<&'static str> {
        Some(match self {
            Self::Uuid => "Uuid",
            Self::DateTime => "DateTime",
            Self::Date => "Date",
            Self::DateTimeLocal => "DateTimeLocal",
            Self::TimeLocal => "TimeLocal",
            Self::Uri => "Uri",
            Self::Ipv4Cidr => "Ipv4Cidr",
            Self::Ipv6Cidr => "Ipv6Cidr",
            Self::Decimal => "Decimal",
            Self::Decimal128 => "Decimal128",
            Self::Email => "Email",
            Self::IdnEmail => "IdnEmail",
            Self::Hostname => "Hostname",
            Self::IdnHostname => "IdnHostname",
            Self::HttpDate => "HttpDate",
            Self::Duration => "Duration",
            Self::UriReference => "UriReference",
            Self::Iri => "Iri",
            Self::IriReference => "IriReference",
            Self::JsonPointer => "JsonPointer",
            Self::RelativeJsonPointer => "RelativeJsonPointer",
            Self::Regex => "Regex",
            Self::UriTemplate => "UriTemplate",
            Self::Ipv4 | Self::Ipv6 | Self::Time | Self::Base64Url | Self::Char => return None,
        })
    }

    /// Returns the `format` (or `contentEncoding`) a description writes for it.
    #[must_use]
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Uuid => "uuid",
            Self::DateTime => "date-time",
            Self::Date => "date",
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
            Self::Time => "time",
            Self::Base64Url => "base64url",
            Self::Decimal => "decimal",
            Self::Decimal128 => "decimal128",
            Self::Char => "char",
            Self::DateTimeLocal => "date-time-local",
            Self::TimeLocal => "time-local",
            Self::Uri => "uri",
            Self::Ipv4Cidr => "ipv4-cidr",
            Self::Ipv6Cidr => "ipv6-cidr",
            Self::Email => "email",
            Self::IdnEmail => "idn-email",
            Self::Hostname => "hostname",
            Self::IdnHostname => "idn-hostname",
            Self::HttpDate => "http-date",
            Self::Duration => "duration",
            Self::UriReference => "uri-reference",
            Self::Iri => "iri",
            Self::IriReference => "iri-reference",
            Self::JsonPointer => "json-pointer",
            Self::RelativeJsonPointer => "relative-json-pointer",
            Self::Regex => "regex",
            Self::UriTemplate => "uri-template",
        }
    }
}
