//! The first porcelain format with `-z` (`wt-status.c`,
//! `wt_shortstatus_print`): `XY path` and `?? path`, each ended by a NUL,
//! paths as they are and from the top of the work tree.

use super::collect::Changes;
use super::v2::{staged, unstaged};

/// A line per changed path, then a line per untracked one.
pub(super) fn body(changes: &Changes, out: &mut Vec<u8>) {
    // The second format writes a dot where this one leaves a blank.
    let letter = |letter: u8| if letter == b'.' { b' ' } else { letter };
    for (path, entry) in &changes.tracked {
        out.extend_from_slice(&[letter(staged(entry)), letter(unstaged(entry)), b' ']);
        out.extend_from_slice(path);
        out.push(0);
    }
    for path in &changes.untracked {
        out.extend_from_slice(b"?? ");
        out.extend_from_slice(path);
        out.push(0);
    }
}

#[cfg(test)]
mod tests {
    use gix::index::entry::Mode;

    use super::*;
    use crate::native::status::collect::{Entry, Worktree};

    #[test]
    fn a_line_per_path_with_a_blank_for_no_change() {
        let blob = |digit: u8| {
            let id = gix::ObjectId::from_hex(&[digit; 40]).unwrap();
            Some((Mode::FILE, id))
        };
        let entry = |head, index, worktree| Entry {
            head,
            index,
            worktree,
        };
        let mut changes = Changes::default();
        let tracked = [
            ("added", entry(None, blob(b'1'), Worktree::Unchanged)),
            (
                "both",
                entry(blob(b'1'), blob(b'2'), Worktree::Changed(Mode::FILE)),
            ),
            ("gone", entry(blob(b'1'), blob(b'1'), Worktree::Deleted)),
            (
                "linked",
                entry(blob(b'1'), blob(b'1'), Worktree::Changed(Mode::SYMLINK)),
            ),
            ("removed", entry(blob(b'1'), None, Worktree::Unchanged)),
            (
                "sp ace\n",
                entry(blob(b'1'), blob(b'1'), Worktree::Changed(Mode::FILE)),
            ),
        ];
        for (path, entry) in tracked {
            changes.tracked.insert(path.into(), entry);
        }
        changes.untracked = vec!["dir/".into(), "new".into()];
        let mut out = Vec::new();
        body(&changes, &mut out);
        let expected =
            "A  added\0MM both\0 D gone\0 T linked\0D  removed\0 M sp ace\n\0?? dir/\0?? new\0";
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }
}
