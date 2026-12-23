//! What the walks find, and how many commits they read for it.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use gitd_proto::{form, request::Request};
use testkit::{Fixture, Repo};

use super::{Commits, LIMIT, ancestor, range};
use crate::native::{dispatch, log::Commit};

/// The date and parents of the commits 1, 2, ...
type Made<'a> = &'a [(u64, &'a [usize])];

/// What `walk` finds in a made-up history, and the commits it reads.
fn over<T>(
    made: Made<'_>,
    limit: usize,
    walk: impl FnOnce(&mut Commits<'_, usize>) -> T,
) -> (T, Vec<usize>) {
    let mut read = |id: &usize| {
        let (date, parents) = made[id - 1];
        let parents = parents.to_vec();
        Some(Commit { date, parents })
    };
    let mut commits = Commits::new(limit, &mut read);
    let found = walk(&mut commits);
    let known = commits.known.into_keys();
    (found, Vec::from_iter(known.collect::<BTreeSet<_>>()))
}

/// As in a commit-graph of the commits up to `newest`.
fn generation(made: Made<'_>, newest: usize, id: usize) -> u64 {
    let below = made[id - 1]
        .1
        .iter()
        .map(|&id| generation(made, newest, id));
    if id > newest {
        u64::MAX
    } else {
        1 + below.max().unwrap_or(0)
    }
}

fn reached(made: Made<'_>, id: usize) -> BTreeSet<usize> {
    let below = made[id - 1].1.iter().flat_map(|&id| reached(made, id));
    below.chain([id]).collect()
}

#[test]
fn every_pair_of_a_branching_history_matches_the_sets() {
    // Many equal dates. 5 and 6 merge 3 and 4 both ways, 12 is unrelated.
    let made: Made<'_> = &[
        (1, &[]),
        (1, &[1]),
        (2, &[1]),
        (2, &[2]),
        (2, &[3, 4]),
        (3, &[4, 3]),
        (3, &[5]),
        (3, &[6, 7]),
        (4, &[5]),
        (4, &[8, 9]),
        (4, &[6]),
        (9, &[]),
    ];
    for (a, b) in (1..=12).flat_map(|a| (1..=12).map(move |b| (a, b))) {
        let [below, above] = [a, b].map(|id| reached(made, id));
        let (found, _) = over(made, 12, |commits| range::range(commits, a, b));
        assert_eq!(
            BTreeSet::from_iter(found.unwrap()),
            &above - &below,
            "{a}..{b}"
        );
        let expected = Some(above.contains(&a));
        let (found, _) = over(made, 12, |commits| ancestor::by_date(commits, a, b));
        assert_eq!(found, expected, "{a} {b}");
        for newest in [0, 6, 12] {
            let (found, _) = over(made, 12, |commits| {
                ancestor::by_generation(commits, a, b, |&id| Some(generation(made, newest, id)))
            });
            assert_eq!(found, expected, "{a} {b} with a graph up to {newest}");
        }
    }
}

#[test]
fn walks_read_as_far_as_git_and_not_much_further() {
    let parents: Vec<_> = (0..100).map(|id| [id]).collect();
    let line = (1..)
        .zip(&parents)
        .map(|(date, parent)| (date, &parent[usize::from(date == 1)..]));
    let line: Vec<_> = line.collect();
    let up_to = |limit| over(&line, limit, |commits| range::range(commits, 90, 100));
    let found = Some((91..=100).rev().collect());
    assert_eq!(up_to(27), (found, Vec::from_iter(74..=100)), "16 below 90");
    assert_eq!(up_to(26).0, None);

    // All commits of the date of 3, the last that only one side reaches.
    let ties: Made<'_> = &[(1, &[]), (2, &[1]), (2, &[2]), (3, &[3])];
    let (found, read) = over(ties, 9, |commits| ancestor::by_date(commits, 3, 4));
    assert_eq!((found, read), (Some(true), vec![1, 2, 3, 4]));

    // 9 merges the lines 1, 3, 5, 7 and 2, 4, 6, 8, which both sides reach.
    let lines: Made<'_> = &[
        (1, &[]),
        (2, &[]),
        (3, &[1]),
        (4, &[2]),
        (5, &[3]),
        (6, &[4]),
        (7, &[5]),
        (8, &[6]),
        (9, &[7, 8]),
        (10, &[9]),
    ];
    let (found, read) = over(lines, 10, |commits| ancestor::by_date(commits, 9, 10));
    assert_eq!((found, read), (Some(true), vec![7, 8, 9, 10]));

    // 7 merges 3 into the line 6, 5, 4, 2, which git follows first, to the
    // generation of 3 if the graph has it, or else out of the graph.
    let merge: Made<'_> = &[
        (1, &[]),
        (2, &[1]),
        (3, &[2]),
        (4, &[2]),
        (5, &[4]),
        (6, &[5]),
        (7, &[6, 3]),
    ];
    for (newest, read) in [(0, 1..=7), (3, 2..=7)] {
        let found = over(merge, 9, |commits| {
            ancestor::by_generation(commits, 3, 7, |&id| Some(generation(merge, newest, id)))
        });
        assert_eq!(
            found,
            (Some(true), Vec::from_iter(read)),
            "a graph up to {newest}"
        );
    }
}

/// gix asks its object cache before it reads an object. This one only counts.
struct Counter(Arc<AtomicUsize>);

impl gix::odb::pack::cache::Object for Counter {
    fn put(&mut self, _: gix::ObjectId, _: gix::object::Kind, _: &[u8]) {}

    fn get(&mut self, _: &gix::ObjectId, _: &mut Vec<u8>) -> Option<gix::object::Kind> {
        self.0.fetch_add(1, Relaxed);
        None
    }
}

/// Whether `argv` is answered, and then as git does, and the commits read.
fn reads(repo: &Repo, argv: &[&str]) -> (bool, usize) {
    let mut opened = gix::open(repo.path()).unwrap();
    let count = Arc::<AtomicUsize>::default();
    let counter = Arc::clone(&count);
    #[expect(clippy::disallowed_fields, reason = "sets a cache that only counts")]
    opened
        .objects
        .set_object_cache(move || Box::new(Counter(counter.clone())));
    let request = Request {
        cwd: repo.path().to_str().unwrap().to_owned(),
        argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
        env: None,
    };
    let form = form::parse(&request.argv).unwrap().form;
    let reply = dispatch(&form, &opened, repo.path(), &request);
    let git = repo.git(argv).unwrap();
    if let Ok(reply) = &reply {
        let ours = (Some(reply.code), &reply.stdout, &Vec::new());
        assert_eq!(
            ours,
            (git.status.code(), &git.stdout, &git.stderr),
            "{argv:?}"
        );
    }
    (reply.is_ok(), count.load(Relaxed))
}

/// `count` commits a minute apart. With `merges` every eighth one merges the
/// one four before.
fn history(count: usize, merges: bool) -> (Repo, Vec<String>) {
    let commits = (0..).zip(1..=count).map(|(minute, i)| {
        let second = (merges && i % 8 == 0).then(|| i - 4);
        let first = (i > 1).then(|| i - 1);
        (60 * minute, first.into_iter().chain(second).collect())
    });
    let repo = Repo::new(Fixture::Unborn).unwrap();
    let ids = repo.import("", &Vec::from_iter(commits)).unwrap();
    (repo, ids)
}

#[test]
fn a_longer_history_is_not_read_for_the_same_range() {
    for (merges, graph) in [(false, false), (false, true), (true, false), (true, true)] {
        let read = [200, 400].map(|count| {
            let (repo, ids) = history(count, merges);
            if graph {
                assert!(
                    repo.git(&["commit-graph", "write", "--reachable"])
                        .unwrap()
                        .status
                        .success()
                );
            }
            let [old, side, tip] = [10, 2, 0].map(|back| ids[count - back].as_str());
            let [range, reverse] = [format!("{old}..{tip}"), format!("{tip}..{old}")];
            [
                &["rev-list", "--count", &range][..],
                &["rev-list", "--count", &reverse],
                &["rev-list", "--parents", &range, "--"],
                &["log", "--format=%H", &range, "--"],
                &["log", "--reverse", "-n3", "--format=%P", &range, "--"],
                &["merge-base", "--is-ancestor", old, tip],
                &["merge-base", "--is-ancestor", tip, side],
            ]
            .map(|argv| {
                let (native, read) = reads(&repo, argv);
                assert!(native, "{argv:?}");
                read
            })
        });
        assert_eq!(read[0], read[1], "merges {merges}, graph {graph}");
    }
}

#[test]
fn a_range_that_takes_more_commits_than_the_limit_is_left_to_git() {
    for (count, native) in [(LIMIT, true), (LIMIT + 1, false)] {
        let (repo, ids) = history(count, false);
        let range = format!("{}..{}", ids[1], ids[count]);
        let read = reads(&repo, &["rev-list", "--count", &range]);
        assert_eq!(read, (native, LIMIT), "{count} commits");
    }
}

#[test]
fn parents_left_unread_are_limited_too() {
    for (parents, native) in [(LIMIT, true), (LIMIT + 1, false)] {
        // The walk ends when it has read the merge, 17 below what it excludes.
        let mut commits = vec![(0, Vec::new()); parents];
        commits.push((60, (1..=parents).collect()));
        commits.extend(
            (2..)
                .zip(1..=17)
                .map(|(minute, i)| (60 * minute, vec![parents + i])),
        );
        let repo = Repo::new(Fixture::Unborn).unwrap();
        let ids = repo.import("", &commits).unwrap();
        let range = format!("{}..{}", ids[parents + 17], ids[parents + 18]);
        let read = reads(&repo, &["rev-list", "--count", &range]);
        assert_eq!(read.0, native, "{parents} parents");
    }
}

#[test]
fn a_tree_line_that_names_a_commit_git_also_meets_is_left_to_git() {
    let (repo, ids) = history(30, false);
    // `import`, the one branch, points at 30.
    let head = ["symbolic-ref", "HEAD", "refs/heads/import"];
    assert!(repo.git(&head).unwrap().status.success());
    let who = "A <a@x> 1700009000 +0000";
    let write = |lines: String| {
        let raw = format!("{lines}\nauthor {who}\ncommitter {who}\n\nodd\n");
        std::fs::write(repo.path().join("raw"), raw).unwrap();
        let write = ["hash-object", "-t", "commit", "-w", "--literally", "raw"];
        let id = String::from_utf8(repo.git(&write).unwrap().stdout).unwrap();
        id.trim().to_owned()
    };
    let native = |argv: &[&str]| reads(&repo, argv).0;

    let odd = write(format!("tree {}", ids[30]));
    let [above, beside] = [30, 20].map(|i| format!("{odd}..{}", ids[i]));
    assert!(!native(&["rev-list", "--count", &above]));
    assert!(!native(&["merge-base", "--is-ancestor", &odd, &ids[30]]));
    assert!(native(&["rev-list", "--count", &beside]));
    assert!(native(&["log", "--format=%H", &beside, "--"]));
    // Only %D makes git load 30, which HEAD names, before it reads the tree.
    let [plain, odd] = [&ids[10], &odd].map(|left| format!("{left}..{}", ids[20]));
    assert!(native(&["log", "--format=%D", &plain, "--"]));
    assert!(!native(&["log", "--format=%D", &odd, "--"]));

    // Git reads 30 and 29, and so knows 28 as a commit.
    for (tree, expect) in [(29, false), (28, false), (27, true)] {
        let odd = write(format!("tree {}\nparent {}", ids[tree], ids[30]));
        let call = ["merge-base", "--is-ancestor", &ids[30], &odd];
        assert_eq!(native(&call), expect, "{tree}");
    }
}
