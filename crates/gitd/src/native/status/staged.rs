//! HEAD against the index (`wt-status.c`,
//! `wt_status_collect_changes_index`).

use std::collections::BTreeMap;

use gix::bstr::BString;
use gix::diff::index::ChangeRef;
use gix::index::entry::Mode;
use gix::status::tree_index::TrackRenames;

use super::collect::{Entry, Worktree};

/// HEAD against the index, or `None` where git would look for renames or
/// a submodule is involved.
pub(super) fn staged(
    repo: &gix::Repository,
    head_tree: &gix::hash::oid,
    index: &gix::index::State,
    copies: bool,
) -> Option<BTreeMap<BString, Entry>> {
    let _span = gix::trace::coarse!("gitd.head_index");
    let mut tracked = BTreeMap::new();
    let (mut added, mut deleted, mut submodule) = (false, false, false);
    let side = |mode: Mode, id: &gix::hash::oid| Some((mode, id.to_owned()));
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
                    submodule = true;
                    return Ok(std::ops::ControlFlow::Break(()));
                }
            };
            added |= head.is_none();
            deleted |= index.is_none();
            submodule |= [head, index]
                .iter()
                .flatten()
                .any(|(mode, _)| *mode == Mode::COMMIT);
            let worktree = Worktree::Unchanged;
            let entry = Entry {
                head,
                index,
                worktree,
            };
            let changed = tracked.insert(path.as_ref().to_owned(), entry).is_some();
            submodule |= changed;
            Ok(std::ops::ControlFlow::Continue(()))
        },
    )
    .ok()?;
    let renames = added && (deleted || (copies && tracked.len() > 1));
    (!submodule && !renames).then_some(tracked)
}
