//! Porcelain v1 uses root-relative paths. With LF it quotes even spaces,
//! and with NUL it emits the raw path bytes.

use super::collect::Changes;
use super::v2::{staged, unstaged};

/// A line per changed path, then a line per untracked one.
pub(super) fn body(changes: &Changes, nul: bool, quote_high: bool, out: &mut Vec<u8>) {
    // The second format writes a dot where this one leaves a blank.
    let letter = |letter: u8| if letter == b'.' { b' ' } else { letter };
    for (path, entry) in &changes.tracked {
        out.extend_from_slice(&[letter(staged(entry)), letter(unstaged(entry)), b' ']);
        line(path, nul, quote_high, out);
    }
    for path in &changes.untracked {
        out.extend_from_slice(b"?? ");
        line(path, nul, quote_high, out);
    }
}

fn line(path: &[u8], nul: bool, quote_high: bool, out: &mut Vec<u8>) {
    if nul {
        out.extend_from_slice(path);
        out.push(0);
    } else {
        super::super::quote::c_style_with_spaces(path, quote_high, out);
        out.push(b'\n');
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
        body(&changes, true, true, &mut out);
        let expected =
            "A  added\0MM both\0 D gone\0 T linked\0D  removed\0 M sp ace\n\0?? dir/\0?? new\0";
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }
}
