#![doc = include_str!("../README.md")]
// Every request goes through this crate: `push_str(&format!(..))` and `.map(|x| format!(..)).collect()` allocate a
// `String` per piece. The workspace allows both for code that runs once; `codec::push_all` appends without one.
#![warn(clippy::format_push_string, clippy::format_collect)]

#[macro_use]
mod ser;

mod auth;
#[cfg(feature = "base64")]
mod base64;
mod binary;
mod builder;
mod builder_typestate;
mod checks;
#[cfg(feature = "client")]
mod client;
mod codec;
mod coerce;
mod decimal;
mod duration;
mod error;
mod escape;
mod exact;
mod finite;
mod format_checks;
mod formats;
mod formatted;
mod full_time;
mod header;
mod http_date;
mod impls;
mod integral;
mod json;
mod json_pointer;
mod links;
mod linkset;
mod media;
mod memo;
mod message;
mod no_seq;
mod nullable;
mod object;
mod params;
mod path;
#[cfg(feature = "regress")]
mod pattern;
mod raw_value;
mod reject;
mod scalar;
mod sealed;
#[cfg(feature = "server")]
mod server;
mod servers;
mod set_cookie;
mod source;
mod status;
mod stream;
mod tagged;
mod text;
mod trace_context;
mod transport;
mod unique_keys;
mod uri;
mod uri_template;
mod violation;
#[cfg(feature = "xml")]
mod xml;
#[cfg(feature = "xml")]
mod xml_tree;

#[doc(hidden)]
pub use auth::Presented;
#[cfg(feature = "base64")]
pub use binary::Base64Url;
pub use binary::Binary;
pub use builder::BuildError;
pub use builder_typestate::{Given, Set, Unset, put};
pub use bytes::Bytes;
#[doc(hidden)]
pub use checks::{InstanceLocation, Violation};
#[cfg(feature = "client")]
pub use client::auth::{Credential, TokenSource};
#[cfg(feature = "oauth")]
pub use client::oauth::{AuthMetadata, DeviceCode, OAuthClient, Refreshing, Token};
#[cfg(feature = "pkce")]
pub use client::oauth::{NoRandomness, Pkce};
#[cfg(feature = "client")]
#[doc(hidden)]
pub use client::transport::send_streaming;
#[cfg(feature = "client")]
pub use client::transport::{Transport, send};
#[cfg(feature = "multipart")]
pub use codec::PartTypes;
pub use decimal::{Decimal, Decimal128};
pub use error::{ApiError, ClientError, ErrorBody};
pub use formatted::Formatted;
pub use formatted::UuidStr;
pub use formatted::{DateStr, DateTimeLocalStr, DateTimeStr, Decimal128Str, DecimalStr, DurationStr, HttpDateStr};
pub use formatted::{EmailStr, HostnameStr, IdnEmailStr, IdnHostnameStr};
pub use formatted::{Ipv4CidrStr, Ipv6CidrStr, IriReferenceStr, IriStr, JsonPointerStr, RegexStr};
pub use formatted::{RelativeJsonPointerStr, TimeLocalStr, UriReferenceStr, UriStr, UriTemplateStr};
pub use full_time::FullTime;
/// The `http` crate that [`Request`], [`Response`] and their parts come from.
pub use http;
#[cfg(feature = "ipnet")]
pub use ipnet;
#[cfg(feature = "jiff")]
pub use jiff;
pub use links::Exchange;
/// The header and body helpers of a request and a response that generated code calls. Your code uses the
/// `headers()` of `http`.
#[doc(hidden)]
pub use message::Message;
pub use message::{Request, Response};
pub use nullable::Nullable;
#[doc(hidden)]
pub use reject::ProblemMember;
pub use reject::{Problem, ProblemError, ProblemSchema, Reason, Rejection};
#[cfg(feature = "server")]
#[doc(hidden)]
pub use server::auth::Verified;
#[cfg(feature = "server")]
pub use server::auth::{Basic, Granted, PassedSecurity};
#[cfg(feature = "server")]
pub use server::conditional::CacheValidators;
#[cfg(feature = "server")]
pub use server::event::Context;
#[cfg(feature = "server")]
pub use server::event::{ClientAddr, peer};
#[cfg(feature = "server")]
pub use server::operation::Operation;
#[cfg(feature = "server")]
pub use server::operation_request::OperationRequest;
#[cfg(feature = "server")]
pub use server::serve::HandlerRequest;
#[cfg(feature = "server")]
#[doc(hidden)]
pub use server::service::Endpoint;
#[cfg(feature = "server")]
pub use server::service::{ApiService, ErrorResponses, Secured, Server, read_body};
pub use servers::ServerUrl;
pub use set_cookie::SetCookie;
pub use source::{Blob, Body, ByteStream, Sse};
pub use stream::{Framing, ItemSink, ItemStream, Items, Streamed};
#[cfg(any(feature = "client", feature = "server"))]
pub use tower_service::Service;
#[doc(hidden)]
pub use transport::MaybeSync;
pub use transport::browser;
pub use transport::{MaybeSend, Pending, block_on};
#[cfg(feature = "url")]
pub use url;
#[cfg(feature = "uuid")]
pub use uuid;

/// What generated code calls: codecs, parameter styles, routing, the checks of a value and `serve`. It is not for your
/// code. It changes with the generator. The version of Honig is pinned to the version of the generator.
#[doc(hidden)]
pub mod __private {
    pub use crate::auth::*;
    #[cfg(feature = "base64")]
    pub use crate::base64::*;
    pub use crate::binary::*;
    pub use crate::builder::{Builder, field};
    /// Library types of formats, decoded with their text checked.
    pub mod formats {
        pub use crate::formats::*;
    }
    pub use crate::checks::*;
    #[cfg(feature = "client")]
    pub use crate::client::auth::*;
    #[cfg(feature = "oauth")]
    pub use crate::client::oauth::*;
    #[cfg(feature = "client")]
    pub use crate::client::transport::*;
    pub use crate::codec::*;
    pub use crate::coerce::*;
    pub use crate::error::not_implemented;
    pub use crate::exact::is_multiple;
    pub use crate::header::{browser_refuses, header_text};
    pub use crate::json::{JsonText, format_text, to_value};
    pub use crate::links::*;
    pub use crate::linkset::*;
    pub use crate::media::*;
    pub use crate::memo::Memo;
    pub use crate::message::*;
    pub use crate::no_seq::NoSeq;
    pub use crate::nullable::{not_null, required_nullable};
    pub use crate::params::*;
    #[cfg(feature = "regress")]
    pub use crate::pattern::*;
    pub use crate::reject::*;
    pub use crate::sealed::Sealed;
    #[cfg(feature = "server")]
    pub use crate::server::auth::*;
    #[cfg(feature = "server")]
    pub use crate::server::operation::*;
    #[cfg(feature = "server")]
    pub use crate::server::route::*;
    #[cfg(feature = "server")]
    pub use crate::server::serve::*;
    #[cfg(feature = "server")]
    pub use crate::server::service::{BoxFuture, Operations};
    pub use crate::servers::*;
    pub use crate::source::*;
    pub use crate::status::*;
    pub use crate::stream::*;
    pub use crate::tagged::*;
    pub use crate::text::*;
    pub use crate::trace_context::*;
    pub use crate::transport::*;
    pub use crate::unique_keys::UniqueKeys;
    #[cfg(feature = "xml")]
    pub use crate::xml::*;
    #[cfg(feature = "xml")]
    pub use crate::xml_tree::*;
}

#[cfg(feature = "reqwest")]
pub use client::adapters::reqwest::{Execute, ReqwestTransport};
#[cfg(feature = "reqwest-middleware")]
pub use client::adapters::reqwest_middleware::{IdempotentOnly, ReqwestMiddlewareTransport};
#[cfg(feature = "client")]
pub use client::adapters::tower::TowerTransport;
#[cfg(feature = "ureq")]
pub use client::adapters::ureq::UreqTransport;
