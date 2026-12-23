//! HEAD against the index (`wt-status.c`,
//! `wt_status_collect_changes_index`).

use std::collections::BTreeMap;

use gix::bstr::BString;
use gix::diff::index::ChangeRef;
use gix::index::entry::Mode;
use gix::status::tree_index::TrackRenames;

use super::collect::{Entry, Worktree};
use crate::native::objects::Objects;

/// HEAD against the index, or `None` where git would look for renames.
/// A submodule is compared by its commit alone, whatever is configured
/// (`wt-status.c`, `wt_status_collect_changes_index`).
pub(in crate::native) fn staged(
    objects: Objects<'_>,
    head_tree: &gix::hash::oid,
    index: &gix::index::State,
    renames: Option<bool>,
) -> Option<BTreeMap<BString, Entry>> {
    let _span = gix::trace::coarse!("gitd.head_index");
    let repo = objects.repo();
    let mut tracked = BTreeMap::new();
    let (mut added, mut deleted, mut refused) = (false, false, false);
    let side = |mode: Mode, id: &gix::hash::oid| Some((mode, id.to_owned()));
    #[expect(clippy::disallowed_methods, reason = "`objects` was judged")]
    repo.tree_index_status(
        head_tree,
        index,
        None,
        TrackRenames::Disabled,
        |change, _, _| {
            let (path, head, index) = match &change {
                ChangeRef::Addition {
                    location,
                    entry_mode,
                    id,
                    ..
                } => (location, None, side(*entry_mode, id)),
                ChangeRef::Deletion {
                    location,
                    entry_mode,
                    id,
                    ..
                } => (location, side(*entry_mode, id), None),
                ChangeRef::Modification {
                    location,
                    previous_entry_mode,
                    previous_id,
                    entry_mode,
                    id,
                    ..
                } => (
                    location,
                    side(*previous_entry_mode, previous_id),
                    side(*entry_mode, id),
                ),
                ChangeRef::Rewrite { .. } => {
                    refused = true;
                    return Ok(std::ops::ControlFlow::Break(()));
                }
            };
            let gitlink =
                |side: super::collect::Side| side.is_some_and(|(mode, _)| mode == Mode::COMMIT);
            // Leave type changes and suppressed staged deletions to Git.
            if gitlink(head) || gitlink(index) {
                refused |= renames.is_none();
                let plain = repo
                    .workdir()
                    .and_then(|root| super::submodule::plain(repo, root));
                refused |= plain != Some(true);
            }
            if head.is_some() && index.is_some() {
                refused |= gitlink(head) != gitlink(index);
            }
            added |= head.is_none();
            deleted |= index.is_none();
            let worktree = Worktree::Unchanged;
            let entry = Entry {
                head,
                index,
                worktree,
            };
            refused |= tracked.insert(path.as_ref().to_owned(), entry).is_some();
            Ok(std::ops::ControlFlow::Continue(()))
        },
    )
    .ok()?;
    let renames = renames.is_some_and(|copies| added && (deleted || (copies && tracked.len() > 1)));
    (!refused && !renames).then_some(tracked)
}
