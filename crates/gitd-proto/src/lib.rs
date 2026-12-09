//! The wire protocol between a client and `gitd`, and what every client
//! needs around it: where the socket is, when to use the daemon at all, how
//! to start it. The protocol itself is specified in `docs/PROTOCOL.md`.
//!
//! Clients start once per git call, so this crate stays small. It must never
//! depend on gix.

pub mod client;
pub mod env;
pub mod form;
pub mod frame;
pub mod launch;
mod line;
pub mod policy;
pub mod request;
pub mod socket;
#[cfg(windows)]
pub mod windows_identity;

/// The protocol version this crate speaks.
pub const VERSION: u64 = 1;
