//! `git log -n <N> --format=%H`.
//!
//! 1. arguments: `form::Log`, the count and how ids are joined.
//! 2. repository: history as git sees it is the history in the objects: no
//!    shallow file, grafts or replace refs, and no signature output.
//! 3. output: git's walk from HEAD (`walk`), each commit read the way git
//!    reads it (`parse`), the ids joined (`format`).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::hash::Hash;

use gitd_proto::form::{Ending, Log};
use gix::ObjectId;

pub(super) fn answer(log: &Log, repo: &gix::Repository) -> Option<Vec<u8>> {
    let replace_refs = repo.references().ok()?;
    let replaced = replace_refs
        .prefixed("refs/replace/")
        .ok()?
        .next()
        .is_some();
    let grafts = repo.common_dir().join("info").join("grafts");
    let signatures = repo.config_snapshot().string("log.showSignature").is_some();
    if replaced || repo.is_shallow().ok()? || grafts.exists() || signatures {
        return None;
    }
    let start = super::head(repo)?;
    let max_count = usize::try_from(log.max_count).ok()?;
    let ids = walk(start, max_count, |id| {
        let object = repo.try_find_object(*id).ok()??;
        (object.kind == gix::object::Kind::Commit)
            .then(|| parse(&object.data))
            .flatten()
    })?;
    Some(format(&ids, log.ending))
}

/// What the walk needs of a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Commit<Id> {
    /// The committer timestamp, as git's `parse_commit_date` reads it.
    pub(super) date: u64,
    pub(super) parents: Vec<Id>,
}

/// The first `count` commits of git's default walk from `start` (revision.c,
/// `get_revision_1` in streaming mode): a priority queue on commit date,
/// newest first, where equal dates leave in the order they were queued
/// (`prio_queue` breaks ties with an insertion counter). Each commit shown
/// queues its parents, first parent first, unless they were queued before.
///
/// git reads the start commit before the walk and the parents of every
/// commit it shows, and dies on one it cannot read, so `read` is asked for
/// exactly those and `None` from it ends the walk with `None`.
fn walk<Id: Copy + Eq + Hash + Ord>(
    start: Id,
    count: usize,
    mut read: impl FnMut(&Id) -> Option<Commit<Id>>,
) -> Option<Vec<Id>> {
    let mut queue = BinaryHeap::new();
    let mut queued = 0_u64;
    let first = read(&start)?;
    queue.push((first.date, Reverse(queued), start, first.parents));
    let mut seen = HashSet::from([start]);
    let mut shown = Vec::new();
    while shown.len() < count {
        let Some((_, _, id, parents)) = queue.pop() else {
            break;
        };
        for parent in parents {
            if seen.contains(&parent) {
                continue;
            }
            let commit = read(&parent)?;
            seen.insert(parent);
            queued += 1;
            queue.push((commit.date, Reverse(queued), parent, commit.parents));
        }
        shown.push(id);
    }
    Some(shown)
}

/// The parents and commit date of a raw commit, read as git's
/// `parse_commit_buffer` reads them: `tree`, then `parent` lines, then the
/// date after the last `>` of the `committer` line, which must directly
/// follow `author`.
///
/// git reads some malformed commits leniently (a date it cannot find counts
/// as 0, and the commit-graph keeps only 34 bits of it). Those, upper-case
/// hex and anything else unusual are `None` here: the caller falls back.
pub(super) fn parse(raw: &[u8]) -> Option<Commit<ObjectId>> {
    let (_tree, mut rest) = hex_line(raw.strip_prefix(b"tree ")?)?;
    let mut parents = Vec::new();
    while let Some(line) = rest.strip_prefix(b"parent ") {
        let (parent, after) = hex_line(line)?;
        parents.push(parent);
        rest = after;
    }
    let (author, rest) = split_line(rest)?;
    let (committer, _) = split_line(rest)?;
    author.strip_prefix(b"author ")?;
    let committer = committer.strip_prefix(b"committer ")?;
    let email_end = committer.iter().rposition(|&byte| byte == b'>')?;
    let (date, zone) = split_at_byte(committer[email_end + 1..].strip_prefix(b" ")?, b' ')?;
    if date.is_empty() || !date.iter().all(u8::is_ascii_digit) || zone.is_empty() {
        return None;
    }
    let date: u64 = std::str::from_utf8(date).ok()?.parse().ok()?;
    (date < 1 << 34).then_some(Commit { date, parents })
}

/// Forty lower-case hex digits and a newline, and what follows.
fn hex_line(bytes: &[u8]) -> Option<(ObjectId, &[u8])> {
    let (hex, rest) = split_line(bytes)?;
    let lower_hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    if hex.len() != 40 || !hex.iter().all(lower_hex) {
        return None;
    }
    Some((ObjectId::from_hex(hex).ok()?, rest))
}

/// The line up to its newline, and what follows it.
fn split_line(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    split_at_byte(bytes, b'\n')
}

fn split_at_byte(bytes: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let end = bytes.iter().position(|&byte| byte == at)?;
    Some((&bytes[..end], &bytes[end + 1..]))
}

/// `%H` per commit, joined as `ending` says.
fn format(ids: &[ObjectId], ending: Ending) -> Vec<u8> {
    let mut out = Vec::with_capacity(ids.len() * 41);
    for (index, id) in ids.iter().enumerate() {
        if ending == Ending::Separator && index > 0 {
            out.push(b'\n');
        }
        out.extend_from_slice(id.to_string().as_bytes());
        if ending == Ending::Terminator {
            out.push(b'\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walks a made-up history given as `(id, date, parents)`.
    fn walk_over(history: &[(u32, u64, &[u32])], start: u32, count: usize) -> Option<Vec<u32>> {
        let mut reads = Vec::new();
        let walked = walk(start, count, |id| {
            reads.push(*id);
            let &(_, date, parents) = history.iter().find(|(known, ..)| known == id)?;
            let parents = parents.to_vec();
            Some(Commit { date, parents })
        });
        let mut unique = reads.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(
            unique.len(),
            reads.len(),
            "a commit is read once: {reads:?}"
        );
        walked
    }

    #[test]
    fn newest_first_and_ties_in_queue_order() {
        // 6 merges 4 and 5, which share a date; 3 is older than its parent 1
        // (clock skew), so it comes out late although it is near the top.
        let history: &[(u32, u64, &[u32])] = &[
            (6, 100, &[4, 5]),
            (5, 50, &[3]),
            (4, 50, &[2]),
            (3, 10, &[1]),
            (2, 40, &[1]),
            (1, 30, &[]),
        ];
        assert_eq!(walk_over(history, 6, 10), Some(vec![6, 4, 5, 2, 1, 3]));
        assert_eq!(walk_over(history, 6, 3), Some(vec![6, 4, 5]));
        assert_eq!(walk_over(history, 6, 0), Some(vec![]));
        assert_eq!(walk_over(history, 3, 10), Some(vec![3, 1]));
    }

    #[test]
    fn equal_dates_keep_first_parent_first() {
        let history: &[(u32, u64, &[u32])] =
            &[(9, 5, &[7, 8]), (8, 5, &[1]), (7, 5, &[1]), (1, 5, &[])];
        assert_eq!(walk_over(history, 9, 10), Some(vec![9, 7, 8, 1]));
        let swapped: &[(u32, u64, &[u32])] =
            &[(9, 5, &[8, 7]), (8, 5, &[1]), (7, 5, &[1]), (1, 5, &[])];
        assert_eq!(walk_over(swapped, 9, 10), Some(vec![9, 8, 7, 1]));
    }

    #[test]
    fn an_unreadable_commit_matters_only_where_git_reads_it() {
        // 2 is missing. git reads it as a parent of 3, the second commit shown.
        let history: &[(u32, u64, &[u32])] = &[(4, 9, &[3]), (3, 8, &[2])];
        assert_eq!(walk_over(history, 4, 1), Some(vec![4]));
        assert_eq!(walk_over(history, 4, 2), None);
        assert_eq!(walk_over(history, 2, 0), None, "the start is always read");
    }

    const TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbe4904d";
    const PARENT: &str = "1111111111111111111111111111111111111111";
    const OTHER: &str = "2222222222222222222222222222222222222222";

    fn commit(parents: &[&str], committer: &str) -> Vec<u8> {
        let mut raw = ["tree ", TREE, "\n"].concat();
        for parent in parents {
            raw.extend(["parent ", parent, "\n"]);
        }
        raw.extend(["author A U Thor <a@example.com> 1 +0000\n", committer]);
        raw.push_str("\n\nmessage\n");
        raw.into_bytes()
    }

    fn id(hex: &str) -> ObjectId {
        ObjectId::from_hex(hex.as_bytes()).unwrap()
    }

    #[test]
    fn parents_and_date_are_read_like_git() {
        let ok = "committer C O Mitter <c@example.com> 946684800 +0900";
        let parsed = parse(&commit(&[PARENT, OTHER], ok)).unwrap();
        assert_eq!(parsed.parents, [id(PARENT), id(OTHER)]);
        assert_eq!(parsed.date, 946_684_800);
        assert_eq!(
            parse(&commit(&[], ok)).unwrap().parents,
            Vec::<ObjectId>::new()
        );
        // git takes the last `>`, so one in the name does not matter.
        let odd_name = "committer C <x> <c@example.com> 7 +0000";
        assert_eq!(parse(&commit(&[], odd_name)).unwrap().date, 7);
        // Headers after committer, such as gpgsig, do not matter.
        let mut signed = commit(&[], ok);
        let at = signed.iter().position(|&b| b == b'\n').unwrap() + 1;
        let at = at + signed[at..].iter().position(|&b| b == b'\n').unwrap() + 1;
        let at = at + signed[at..].iter().position(|&b| b == b'\n').unwrap() + 1;
        signed.splice(at..at, b"gpgsig x\n".iter().copied());
        assert_eq!(parse(&signed).unwrap().date, 946_684_800);
    }

    #[test]
    fn what_git_reads_leniently_is_left_to_git() {
        let ok = "committer C <c@example.com> 1 +0000";
        for committer in [
            "committer C <c@example.com>  1 +0000",
            "committer C <c@example.com> -1 +0000",
            "committer C <c@example.com> 1x +0000",
            "committer C <c@example.com> 1",
            "committer C <c@example.com> +0000",
            "committer C c@example.com 1 +0000",
            "committer C <c@example.com> 17179869184 +0000",
            "committer C <c@example.com> 99999999999999999999999 +0000",
            "committerC <c@example.com> 1 +0000",
        ] {
            assert_eq!(parse(&commit(&[], committer)), None, "{committer}");
        }
        let upper = PARENT.replace('1', "A");
        assert_eq!(parse(&commit(&[&upper], ok)), None);
        assert_eq!(parse(&commit(&["1111"], ok)), None);
        let no_author = format!("tree {TREE}\ncommitter C <c@example.com> 1 +0000\n");
        assert_eq!(parse(no_author.as_bytes()), None);
        assert_eq!(parse(b""), None);
        assert_eq!(parse(&commit(&[], ok)[5..]), None, "no tree");
    }

    #[test]
    fn ids_end_with_or_are_separated_by_newlines() {
        let ids = [id(PARENT), id(OTHER)];
        let terminated = format!("{PARENT}\n{OTHER}\n");
        assert_eq!(format(&ids, Ending::Terminator), terminated.as_bytes());
        let separated = format!("{PARENT}\n{OTHER}");
        assert_eq!(format(&ids, Ending::Separator), separated.as_bytes());
        assert_eq!(format(&ids[..1], Ending::Separator), PARENT.as_bytes());
        assert_eq!(format(&[], Ending::Terminator), b"");
        assert_eq!(format(&[], Ending::Separator), b"");
    }
}
