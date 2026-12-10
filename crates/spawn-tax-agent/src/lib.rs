//! Linux spawn-tax simulator's scanning service.
#![cfg(target_os = "linux")]

pub mod cache;
mod log;
pub mod profile;
mod queue;
mod scan;
mod server;

pub use server::serve;
mod handler;
