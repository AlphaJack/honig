<!-- Generated from src/emit/rust/syntax.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Format | Without its feature | With `uuid`, `url`, `ipnet` and `jiff` |
|---|---|---|
| `base64url` | `api::Base64Url` |  |
| `char` | `char` |  |
| `date` | `api::DateStr` | `api::jiff::civil::Date` |
| `date-time` | `api::DateTimeStr` | `api::jiff::Timestamp` |
| `date-time-local` | `api::DateTimeLocalStr` | `api::jiff::civil::DateTime` |
| `decimal` | `api::DecimalStr` |  |
| `decimal128` | `api::Decimal128Str` |  |
| `duration` | `api::DurationStr` |  |
| `email` | `api::EmailStr` |  |
| `hostname` | `api::HostnameStr` |  |
| `http-date` | `api::HttpDateStr` |  |
| `idn-email` | `api::IdnEmailStr` |  |
| `idn-hostname` | `api::IdnHostnameStr` |  |
| `ipv4` | `std::net::Ipv4Addr` |  |
| `ipv4-cidr` | `api::Ipv4CidrStr` | `api::ipnet::Ipv4Net` |
| `ipv6` | `std::net::Ipv6Addr` |  |
| `ipv6-cidr` | `api::Ipv6CidrStr` | `api::ipnet::Ipv6Net` |
| `iri` | `api::IriStr` |  |
| `iri-reference` | `api::IriReferenceStr` |  |
| `json-pointer` | `api::JsonPointerStr` |  |
| `regex` | `api::RegexStr` |  |
| `relative-json-pointer` | `api::RelativeJsonPointerStr` |  |
| `time` | `api::FullTime` |  |
| `time-local` | `api::TimeLocalStr` | `api::jiff::civil::Time` |
| `uri` | `api::UriStr` | `api::url::Url` |
| `uri-reference` | `api::UriReferenceStr` |  |
| `uri-template` | `api::UriTemplateStr` |  |
| `uuid` | `api::UuidStr` | `api::uuid::Uuid` |
