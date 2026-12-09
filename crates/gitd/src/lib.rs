//! `gitd`: a per-user daemon that answers git invocations over a local socket.
//!
//! This first version hands every request to the real git. See `docs/DESIGN.md`.

pub mod daemon;
pub mod protocol;
pub mod socket;

/// Whether the daemon answers `argv` (the arguments after `git`) in-process
/// rather than by running git. Nothing is handled in-process yet.
///
/// A client that is itself a process uses this to decide whether going
/// through the daemon saves anything: a request the daemon would only pass on
/// to git costs two processes, where running git directly costs one.
pub fn is_native(_argv: &[String]) -> bool {
    false
}
