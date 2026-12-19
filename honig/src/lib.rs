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
mod by_kind;
mod canonical;
mod checks;
#[cfg(feature = "client")]
mod client;
#[cfg(feature = "websocket")]
mod close;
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
#[cfg(feature = "pattern")]
mod pattern;
mod pattern_time;
mod raw_value;
mod reject;
#[cfg(feature = "server")]
mod request_body;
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
#[cfg(any(not(target_arch = "wasm32"), feature = "websocket"))]
mod waker;
#[cfg(feature = "websocket")]
pub mod websocket;
#[cfg(feature = "xml")]
mod xml;
#[cfg(feature = "xml")]
mod xml_tree;

#[cfg(feature = "server")]
pub use auth::Presented;
#[cfg(feature = "base64")]
pub use base64::Base64Url;
pub use binary::Binary;
pub use builder::BuildError;
#[doc(hidden)]
pub use builder_typestate::Unset;
pub use builder_typestate::{Checked, Set};
pub use bytes::Bytes;
#[cfg(feature = "client")]
pub use client::auth::{Credential, TokenSource};
#[cfg(all(feature = "client", feature = "base64"))]
pub use client::oauth::{AuthMetadata, DeviceCode, OAuthClient, Refreshing, Token};
#[cfg(feature = "pkce")]
pub use client::oauth::{NoRandomness, Pkce};
#[cfg(feature = "client")]
pub use client::transport::{Transport, send};
#[cfg(feature = "base64")]
pub use codec::PartTypes;
pub use decimal::{Decimal, Decimal128};
pub use error::{ApiError, ClientError, ErrorBody, Rejection};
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
pub use message::{Request, Response};
pub use nullable::Nullable;
pub use reject::{Problem, ProblemError, RejectedRequest};
#[cfg(feature = "server")]
pub use server::auth::{Basic, Granted, SecurityRequirement};
#[cfg(feature = "server")]
pub use server::conditional::CacheValidators;
#[cfg(feature = "server")]
pub use server::event::Context;
#[cfg(feature = "server")]
#[cfg(feature = "server")]
pub use server::operation::Operation;
#[cfg(feature = "server")]
pub use server::operation_request::OperationRequest;
#[cfg(feature = "server")]
pub use server::serve::HandlerRequest;
#[cfg(feature = "server")]
pub use server::service::{ApiService, ErrorResponses, Presents, Server, read_body};
pub use servers::ServerUrl;
pub use set_cookie::SetCookie;
pub use source::{Blob, Body, ByteStream, Sse};
pub use status::Undeclared;
pub use stream::{Framing, ItemStream, Items, Sender, Streamed};
#[cfg(any(feature = "client", feature = "server"))]
pub use tower_service::Service;
pub use trace_context::trace_id;
pub use transport::browser;
pub use transport::{BoxFuture, MaybeSend, MaybeSync, block_on};
#[cfg(feature = "url")]
pub use url;
#[cfg(feature = "uuid")]
pub use uuid;
pub use violation::Keyword;

/// What generated code calls: codecs, parameter styles, routing, the checks of a value and `serve`. It is not for your
/// code. It changes with the generator. The version of Honig is pinned to the version of the generator. The crate root
/// has none of them:
///
/// ```compile_fail
/// use honig::Violation;
/// ```
#[doc(hidden)]
pub mod __private {
    pub use crate::auth::*;
    #[cfg(feature = "base64")]
    pub use crate::base64::*;
    pub use crate::binary::*;
    pub use crate::builder::{Builder, parse_field};
    pub use crate::builder_typestate::{parse_unless_failed, set_value};
    pub use crate::by_kind::{ByKind, by_kind};
    /// Library types of formats, decoded with their text checked.
    pub mod formats {
        pub use crate::formats::*;
    }
    pub use crate::checks::*;
    #[cfg(feature = "client")]
    pub use crate::client::auth::*;
    #[cfg(all(feature = "client", feature = "base64"))]
    pub use crate::client::oauth::*;
    #[cfg(feature = "client")]
    pub use crate::client::transport::*;
    pub use crate::codec::*;
    pub use crate::coerce::*;
    pub use crate::error::{not_implemented, unexpected_status};
    pub use crate::exact::{compare, is_multiple};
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
    #[cfg(feature = "pattern")]
    pub use crate::pattern::*;
    pub use crate::pattern_time::limited;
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
    pub use crate::server::service::{CatchUnwind, Operations};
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
    pub use futures_core::Stream;
}

#[cfg(feature = "reqwest")]
pub use client::adapters::reqwest::{Execute, ReqwestTransport};
#[cfg(feature = "reqwest-middleware")]
pub use client::adapters::reqwest_middleware::{IdempotentOnly, ReqwestMiddlewareTransport};
#[cfg(feature = "client")]
pub use client::adapters::tower::TowerTransport;
#[cfg(feature = "ureq")]
pub use client::adapters::ureq::UreqTransport;
