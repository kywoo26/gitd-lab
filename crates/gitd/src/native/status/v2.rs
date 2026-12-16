//! Porcelain v2 lines (`wt-status.c`, `wt_porcelain_v2_print`).

use std::io::Write as _;

use gix::bstr::{BStr, ByteSlice as _};
use gix::index::entry::Mode;

use super::branch::Branch;
use super::collect::{Changes, Entry, Side, Worktree, change};
use crate::native::quote;

/// How paths and line ends are written.
#[derive(Clone, Copy)]
pub(super) struct Layout<'a> {
    /// `-z`: NUL ends a line and paths are written as they are, from the
    /// top of the work tree.
    pub(super) nul: bool,
    /// `core.quotePath`.
    pub(super) quote_high: bool,
    /// Without `-z` paths are written as seen from this directory: the
    /// caller's, from the top of the work tree and with a `/` at its end,
    /// or nothing for the top (`status.relativePaths`).
    pub(super) prefix: &'a [u8],
}

/// The branch lines of `-b`, for a HEAD at `head`.
pub(super) fn header(head: gix::ObjectId, branch: &Branch, layout: Layout<'_>, out: &mut Vec<u8>) {
    let end = if layout.nul { b'\0' } else { b'\n' };
    let separator = char::from(end);
    // Writing to a `Vec` does not fail.
    let _ = write!(out, "# branch.oid {head}{separator}# branch.head ");
    match &branch.name {
        Some(name) => out.extend_from_slice(name),
        None => out.extend_from_slice(b"(detached)"),
    }
    out.push(end);
    let Some(upstream) = &branch.upstream else {
        return;
    };
    out.extend_from_slice(b"# branch.upstream ");
    out.extend_from_slice(&upstream.name);
    out.push(end);
    if let Some((ahead, behind)) = upstream.ahead_behind {
        let _ = write!(out, "# branch.ab +{ahead} -{behind}{separator}");
    }
}

/// A line per changed path, then a line per untracked one.
pub(super) fn body(changes: &Changes, layout: Layout<'_>, out: &mut Vec<u8>) {
    for (path, entry) in &changes.tracked {
        let _ = write!(
            out,
            "1 {}{} {} {:06o} {:06o} {:06o} {} {} ",
            char::from(staged(entry)),
            char::from(unstaged(entry)),
            submodule(entry).as_bstr(),
            mode(entry.head),
            mode(entry.index),
            worktree_mode(entry),
            id(entry.head),
            id(entry.index),
        );
        line(path.as_ref(), layout, out);
    }
    for path in &changes.untracked {
        out.extend_from_slice(b"? ");
        line(path.as_ref(), layout, out);
    }
}

fn line(path: &BStr, layout: Layout<'_>, out: &mut Vec<u8>) {
    if layout.nul {
        out.extend_from_slice(path);
        out.push(0);
    } else {
        let path = quote::relative(path, layout.prefix);
        quote::c_style(&path, layout.quote_high, out);
        out.push(b'\n');
    }
}

/// A side that is missing is all zeros to git.
fn mode(side: Side) -> u32 {
    side.map_or(0, |(mode, _)| mode.bits())
}

fn id(side: Side) -> gix::ObjectId {
    side.map_or(gix::ObjectId::null(gix::hash::Kind::Sha1), |(_, id)| id)
}

/// The index against HEAD.
pub(super) fn staged(entry: &Entry) -> u8 {
    match (entry.head, entry.index) {
        (None, _) => b'A',
        (_, None) => b'D',
        (head, index) if head == index => b'.',
        (Some((head, _)), Some((index, _))) => change(head, index),
    }
}

/// The work tree against the index.
pub(super) fn unstaged(entry: &Entry) -> u8 {
    match (entry.worktree, entry.index) {
        (Worktree::Unchanged, _) => b'.',
        (Worktree::Deleted, _) => b'D',
        (Worktree::Changed(now), Some((index, _))) => change(index, now),
        (Worktree::Changed(_) | Worktree::Submodule(_), _) => b'M',
    }
}

/// The submodule field (`wt_porcelain_v2_submodule_state`): `N...` for a
/// path that is none on any side, else `S` and a letter each for another
/// commit, changed tracked files and untracked files.
pub(super) fn submodule(entry: &Entry) -> [u8; 4] {
    let link = |side: Side| side.is_some_and(|(mode, _)| mode == Mode::COMMIT);
    let dirty = match entry.worktree {
        Worktree::Submodule(dirty) => dirty,
        _ if link(entry.head) || link(entry.index) => super::submodule::Dirty::default(),
        _ => return *b"N...",
    };
    let letter = |set: bool, letter: u8| if set { letter } else { b'.' };
    [
        b'S',
        letter(dirty.new_commits, b'C'),
        letter(dirty.modified, b'M'),
        letter(dirty.untracked, b'U'),
    ]
}

/// git fills the work tree's mode with the index's where it did not look.
fn worktree_mode(entry: &Entry) -> u32 {
    match entry.worktree {
        Worktree::Unchanged => mode(entry.index),
        Worktree::Deleted => 0,
        Worktree::Changed(mode) => mode.bits(),
        Worktree::Submodule(_) => Mode::COMMIT.bits(),
    }
}

#[cfg(test)]
mod tests {
    use gix::index::entry::Mode;

    use super::*;
    use crate::native::status::branch::Upstream;

    const PLAIN: Layout = Layout {
        nul: false,
        quote_high: true,
        prefix: b"",
    };
    const NUL: Layout = Layout {
        nul: true,
        quote_high: true,
        prefix: b"dir/",
    };

    fn oid(digit: char) -> gix::ObjectId {
        let hex: String = std::iter::repeat_n(digit, 40).collect();
        gix::ObjectId::from_hex(hex.as_bytes()).unwrap()
    }

    fn blob(mode: Mode, digit: char) -> (Mode, gix::ObjectId) {
        (mode, oid(digit))
    }

    fn text(out: Vec<u8>) -> String {
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_branch_lines() {
        let lines = |branch: &Branch, layout| {
            let mut out = Vec::new();
            header(oid('a'), branch, layout, &mut out);
            text(out)
        };
        let oid = format!("# branch.oid {}", oid('a'));
        let mut branch = Branch {
            name: None,
            upstream: None,
        };
        assert_eq!(
            lines(&branch, PLAIN),
            format!("{oid}\n# branch.head (detached)\n")
        );
        branch.name = Some("topic/x".into());
        assert_eq!(
            lines(&branch, PLAIN),
            format!("{oid}\n# branch.head topic/x\n")
        );
        branch.upstream = Some(Upstream {
            name: "origin/topic/x".into(),
            ahead_behind: None,
        });
        let gone = format!("{oid}\n# branch.head topic/x\n# branch.upstream origin/topic/x\n");
        assert_eq!(lines(&branch, PLAIN), gone);
        branch.upstream.as_mut().unwrap().ahead_behind = Some((3, 0));
        assert_eq!(lines(&branch, PLAIN), format!("{gone}# branch.ab +3 -0\n"));
        assert_eq!(
            lines(&branch, NUL),
            format!("{gone}# branch.ab +3 -0\n").replace('\n', "\0")
        );
    }

    #[test]
    fn a_line_per_change_and_per_untracked_path() {
        let file = |digit| Some(blob(Mode::FILE, digit));
        let entry = |head, index, worktree| Entry {
            head,
            index,
            worktree,
        };
        let unchanged = Worktree::Unchanged;
        let cases = [
            (
                "m",
                entry(file('1'), file('1'), Worktree::Changed(Mode::FILE)),
            ),
            ("sm", entry(file('1'), file('2'), unchanged)),
            (
                "mm",
                entry(file('1'), file('2'), Worktree::Changed(Mode::FILE)),
            ),
            ("a", entry(None, file('2'), unchanged)),
            ("ad", entry(None, file('2'), Worktree::Deleted)),
            ("d", entry(file('1'), file('1'), Worktree::Deleted)),
            ("sd", entry(file('1'), None, unchanged)),
            (
                "x",
                entry(
                    file('1'),
                    file('1'),
                    Worktree::Changed(Mode::FILE_EXECUTABLE),
                ),
            ),
            (
                "sx",
                entry(file('1'), Some(blob(Mode::FILE_EXECUTABLE, '1')), unchanged),
            ),
            (
                "t",
                entry(file('1'), file('1'), Worktree::Changed(Mode::SYMLINK)),
            ),
            (
                "st",
                entry(Some(blob(Mode::SYMLINK, '1')), file('2'), unchanged),
            ),
            ("with \"quote", entry(None, file('2'), unchanged)),
        ];
        let changes = Changes {
            tracked: cases
                .into_iter()
                .map(|(path, entry)| (path.into(), entry))
                .collect(),
            untracked: vec!["dir/".into(), "tab\there".into()],
        };
        let mut out = Vec::new();
        body(&changes, PLAIN, &mut out);
        let (zero, one, two) = (oid('0'), oid('1'), oid('2'));
        let expected = format!(
            "1 A. N... 000000 100644 100644 {zero} {two} a\n\
             1 AD N... 000000 100644 000000 {zero} {two} ad\n\
             1 .D N... 100644 100644 000000 {one} {one} d\n\
             1 .M N... 100644 100644 100644 {one} {one} m\n\
             1 MM N... 100644 100644 100644 {one} {two} mm\n\
             1 D. N... 100644 000000 000000 {one} {zero} sd\n\
             1 M. N... 100644 100644 100644 {one} {two} sm\n\
             1 T. N... 120000 100644 100644 {one} {two} st\n\
             1 M. N... 100644 100755 100755 {one} {one} sx\n\
             1 .T N... 100644 100644 120000 {one} {one} t\n\
             1 A. N... 000000 100644 100644 {zero} {two} \"with \\\"quote\"\n\
             1 .M N... 100644 100644 100755 {one} {one} x\n\
             ? dir/\n\
             ? \"tab\\there\"\n"
        );
        assert_eq!(text(out), expected);

        let mut out = Vec::new();
        body(&changes, NUL, &mut out);
        let raw = expected
            .replace("\"with \\\"quote\"", "with \"quote")
            .replace("\"tab\\there\"", "tab\there")
            .replace('\n', "\0");
        assert_eq!(text(out), raw);
    }
}
