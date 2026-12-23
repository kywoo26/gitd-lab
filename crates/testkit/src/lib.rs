//! Temporary Git fixtures and byte-for-byte comparisons for integration tests.

mod compare;
mod fixture;
mod git;
mod import;

pub use compare::{assert_git_eq, record_comparison};
pub use fixture::{Fixture, Repo};
pub use git::Git;
