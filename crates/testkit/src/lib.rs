//! Temporary Git fixtures and byte-for-byte comparisons for integration tests.

mod compare;
mod fixture;
mod git;

pub use compare::assert_git_eq;
pub use fixture::{Fixture, Repo};
pub use git::Git;
