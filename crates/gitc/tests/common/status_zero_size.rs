//! Git treats a zero index stat size on a nonempty blob as a smudged entry.

#![expect(
    clippy::as_conversions,
    reason = "Coerce fixture closures to a common function pointer type"
)]
use std::fs;
use std::time::Duration;

use super::cases::{DIFF, config, git, write};
use super::common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

const STATUS: &[&str] = &["status", "--porcelain=v2"];

/// Give the empty worktree file a nonempty blob and genuine, matching stat
/// data via a clean filter in a separate attributes tree (the #141 repro).
fn filtered(h: &Harness) {
    write(h, ".gitattributes", "tracked.txt filter=gen\n");
    git(h, &["add", ".gitattributes"]);
    let tree = h.git(&["write-tree"]);
    assert!(tree.status.success());
    let tree = String::from_utf8(tree.stdout).unwrap();
    git(h, &["rm", "-f", ".gitattributes"]);
    config(h, "filter.gen.clean", "printf hello");
    config(h, "attr.tree", tree.trim());
    write(h, "tracked.txt", "");
    git(h, &["add", "tracked.txt"]);
    git(h, &["commit", "-qm", "empty checkout, nonempty blob"]);
    let blob = h.git(&["cat-file", "blob", "HEAD:tracked.txt"]);
    assert!(blob.status.success());
    assert_eq!(blob.stdout, b"hello");
}

#[test]
fn zero_index_stat_size_matches_git() {
    for (name, setup, expect, modified) in [
        (
            "filter removed",
            (|h: &Harness| {
                filtered(h);
                git(h, &["config", "--unset", "attr.tree"]);
            }) as fn(&Harness),
            Fallback,
            [true, true],
        ),
        (
            "filter now emits different content",
            |h| {
                filtered(h);
                config(h, "filter.gen.clean", "printf other");
            },
            Fallback,
            [true, true],
        ),
        (
            "filter still emits the indexed content",
            filtered,
            Fallback,
            // Status checks the converted content. The name-status diff
            // still reports the size mismatch.
            [false, true],
        ),
        (
            "genuinely empty blob",
            |h| {
                write(h, "tracked.txt", "");
                git(h, &["add", "tracked.txt"]);
                git(h, &["commit", "-qm", "empty blob"]);
            },
            Native,
            [false, false],
        ),
        ("normal nonempty blob", |_| {}, Native, [false, false]),
    ] {
        let mut h = Harness::new(Fixture::Clean);
        h.name = name.into();
        h.env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
        config(&h, "core.autocrlf", "false");
        setup(&h);
        let root = h.repo.path();
        let index = root.join(".git/index");
        let bytes = fs::read(&index).unwrap();
        let stamp = fs::metadata(root.join("tracked.txt"))
            .unwrap()
            .modified()
            .unwrap()
            + Duration::from_secs(10);
        let restore = || {
            fs::write(&index, &bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&index)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
        };
        for (args, modified) in [STATUS, DIFF].into_iter().zip(modified) {
            restore();
            let oracle = h.git(args);
            assert_eq!(oracle.status.code(), Some(0), "{name} {args:?}");
            assert!(oracle.stderr.is_empty(), "{name} {args:?}: {oracle:?}");
            match (modified, args == DIFF) {
                (true, true) => assert_eq!(oracle.stdout, b"M\0tracked.txt\0", "{name}"),
                (true, false) => {
                    assert!(oracle.stdout.starts_with(b"1 .M N... "), "{name}");
                    assert!(oracle.stdout.ends_with(b" tracked.txt\n"), "{name}");
                }
                (false, _) => assert!(oracle.stdout.is_empty(), "{name} {args:?}: {oracle:?}"),
            }
            restore();
            h.assert_route(args, expect, Some(oracle));
        }
    }
}
