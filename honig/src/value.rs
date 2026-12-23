//! JSON values between the wire and the types of an API: decoded, converted from wire text, buffered for a union and
//! written again.
//!
//! The types and the serde layers here pass each other more than serde has methods for. They do it in two ways.
//!
//! A type asks for a treatment by the name of a newtype struct: [`newtype`] lists the names. A deserializer of wire
//! text decides on each of them through [`newtype::Newtype`]. A layer that wraps another passes the name on.
//!
//! What no method of serde can carry goes through a thread local, private to its module:
//!
//! | Module | What it carries | Lasts |
//! |---|---|---|
//! | [`binary`] | The bytes of the parts, for which the value has a marker | One `raw_parts` call |
//! | [`path`] | The pointer of a failure inside a value decoded from its own text | Until the layer around takes it, or the next decode starts |
//! | [`tagged`] | That a union tries a branch, so an error needs no text | One `trial` call |
//! | [`memo`] | The branches that unions picked for a value | While a `Memo` is alive |

pub(crate) mod binary;
pub(crate) mod canonical;
pub(crate) mod convert;
pub(crate) mod decimal;
pub(crate) mod finite;
pub(crate) mod integral;
pub(crate) mod json;
pub(crate) mod member;
pub(crate) mod memo;
pub(crate) mod newtype;
pub(crate) mod no_seq;
pub(crate) mod path;
pub(crate) mod scalar;
pub(crate) mod tagged;
