<!-- Generated from honig/src/formats.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Format | Without its feature | With `uuid`, `url`, `ipnet` and `jiff` | Accepts |
|---|---|---|---|
| `base64url` | `api::Base64Url` |  | Bytes in the URL-safe alphabet of RFC 4648 section 5. Padding is optional. |
| `char` | `char` |  | One Unicode character. |
| `date` | `api::DateStr` | `api::jiff::civil::Date` | RFC 3339 `full-date`. |
| `date-time` | `api::DateTimeStr` | `api::jiff::Timestamp` | RFC 3339 with an offset. |
| `date-time-local` | `api::DateTimeLocalStr` | `api::jiff::civil::DateTime` | A date and a time without an offset. |
| `decimal` | `api::DecimalStr` |  | The digits of a decimal number. |
| `decimal128` | `api::Decimal128Str` |  | A decimal number that IEEE 754 decimal128 represents exactly. |
| `duration` | `api::DurationStr` |  | An ISO 8601 duration of RFC 3339 Appendix A. |
| `email` | `api::EmailStr` |  | An RFC 5321 mail address. An ASCII dot-atom or quoted local part, then `@`, then a host name or an address literal. |
| `hostname` | `api::HostnameStr` |  | An RFC 1123 host name with ASCII labels. A punycode label must decode to a valid name. |
| `http-date` | `api::HttpDateStr` |  | One of the three forms of RFC 9110 section 5.6.7. |
| `idn-email` | `api::IdnEmailStr` |  | An RFC 6531 mail address, an `email` that may contain UTF-8. |
| `idn-hostname` | `api::IdnHostnameStr` |  | An IDNA2008 host name, a `hostname` whose labels may be Unicode. |
| `ipv4` | `std::net::Ipv4Addr` |  | An IPv4 address as four decimal numbers. |
| `ipv4-cidr` | `api::Ipv4CidrStr` | `api::ipnet::Ipv4Net` | An IPv4 address block in the notation of RFC 4632 section 3.1. |
| `ipv6` | `std::net::Ipv6Addr` |  | An IPv6 address of RFC 4291 section 2.2. |
| `ipv6-cidr` | `api::Ipv6CidrStr` | `api::ipnet::Ipv6Net` | An IPv6 address block in the notation of RFC 4291 section 2.3. |
| `iri` | `api::IriStr` |  | An absolute RFC 3987 IRI. |
| `iri-reference` | `api::IriReferenceStr` |  | An RFC 3987 IRI or relative reference. |
| `json-pointer` | `api::JsonPointerStr` |  | An RFC 6901 JSON pointer. |
| `regex` | `api::RegexStr` |  | An ECMA-262 regular expression. |
| `relative-json-pointer` | `api::RelativeJsonPointerStr` |  | A relative JSON pointer. |
| `time` | `api::FullTime` |  | RFC 3339 `full-time` with an offset. |
| `time-local` | `api::TimeLocalStr` | `api::jiff::civil::Time` | A time without an offset. |
| `uri` | `api::UriStr` | `api::url::Url` | An absolute RFC 3986 URI. |
| `uri-reference` | `api::UriReferenceStr` |  | An RFC 3986 URI or relative reference. |
| `uri-template` | `api::UriTemplateStr` |  | An RFC 6570 URI template. |
| `uuid` | `api::UuidStr` | `api::uuid::Uuid` | The hyphenated form of RFC 9562. |
