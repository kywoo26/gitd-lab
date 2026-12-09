//! `git rev-parse HEAD`.
//!
//! 1. arguments: `Form::RevParseHead` has none.
//! 2. repository: HEAD born and unambiguous (`super::head`).
//! 3. output: the id and a newline.

pub(super) fn answer(repo: &gix::Repository) -> Option<Vec<u8>> {
    let id = super::head(repo)?;
    Some(format!("{id}\n").into_bytes())
}
