//! Compare combinations of commits and argument fragments through gitc and gitd.

use std::fs;

use testkit::Fixture;

use super::common::{Expect, Expect::Fallback, Expect::Native, Harness};

const ANCESTOR: [&str; 2] = ["merge-base", "--is-ancestor"];

fn setup(harness: &Harness, args: &[&str]) -> String {
    let result = harness.git(args);
    assert!(result.status.success(), "{args:?}: {result:?}");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn pair(harness: &Harness, left: &str, right: &str, expect: Expect) {
    let range = format!("{left}..{right}");
    harness.assert(&[ANCESTOR[0], ANCESTOR[1], left, right], expect);
    harness.assert(&["rev-list", "--count", &range], expect);
    harness.assert(&["rev-list", &range, "--count"], expect);
}

fn generated(harness: &Harness, names: &[&str]) {
    let mut seed = 0x5837_b93c_u32;
    let mut pick = |len| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as usize % len
    };
    let prefixes = ["--no-pager", "--no-optional-locks"];
    let extras = ["--reverse", "--parents", "--left-right"];
    for _ in 0..64 {
        let mut args: Vec<_> = (0..pick(7)).map(|_| prefixes[pick(2)]).collect();
        let [left, right] = [names[pick(names.len())], names[pick(names.len())]];
        let range = format!("{left}..{right}");
        let list = pick(2) == 0;
        let (command, flag, mut operands) = if list {
            ("rev-list", "--count", vec![range.as_str()])
        } else {
            (ANCESTOR[0], ANCESTOR[1], vec![left, right])
        };
        for _ in 0..=pick(4) {
            operands.insert(pick(operands.len() + 1), flag);
        }
        args.push(command);
        args.extend(operands);
        let expect = if pick(3) == 0 {
            args.push(if list { extras[pick(3)] } else { right });
            Fallback
        } else {
            Native
        };
        harness.assert(&args, expect);
    }
}

#[test]
fn both_directions_across_branches_merges_and_shallow_boundaries() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["update-ref", "refs/heads/topic", "HEAD^^^"]);
    setup(
        &harness,
        &["update-ref", "refs/remotes/origin/topic", "HEAD^^^2"],
    );
    let root = setup(&harness, &["rev-parse", "HEAD~5"]);
    let names = ["HEAD", "main", "topic", "origin/topic", root.as_str()];
    generated(&harness, &names);
    for graph in [false, true] {
        if graph {
            setup(&harness, &["commit-graph", "write", "--reachable"]);
        }
        for left in names {
            for right in names {
                pair(&harness, left, right, Native);
            }
        }
    }

    let boundary = setup(&harness, &["rev-parse", "HEAD^^^"]);
    fs::write(harness.cwd.join(".git/shallow"), format!("{boundary}\n")).unwrap();
    pair(&harness, "HEAD", "topic", Fallback);
    pair(&harness, "topic", "HEAD", Fallback);
    pair(&harness, "HEAD", "HEAD", Fallback);
}

#[test]
fn unsupported_and_ambiguous_fragments_are_left_to_git() {
    let harness = Harness::new(Fixture::Merges);
    let full = setup(&harness, &["rev-parse", "HEAD"]);
    setup(&harness, &["tag", "-a", "-m", "tag", "annotated", "HEAD"]);
    for unsupported in [
        "",
        "missing",
        "HEAD~1",
        "HEAD^{commit}",
        &full[..12],
        "annotated",
    ] {
        pair(&harness, "HEAD", unsupported, Fallback);
        pair(&harness, unsupported, "HEAD", Fallback);
    }
    for extra in ["--parents", "--reverse", "--left-right", "--max-count=1"] {
        harness.assert(&["rev-list", "--count", extra, "HEAD..HEAD"], Fallback);
    }
    for args in [
        &["rev-list", "--count", "HEAD...HEAD"][..],
        &["rev-list", "--count", "HEAD..HEAD", "--", "tracked.txt"],
        &["merge-base", "--is-ancestor", "--all", "HEAD", "HEAD"],
        &["merge-base", "--is-ancestor", "HEAD", "HEAD", "HEAD"],
    ] {
        harness.assert(args, Fallback);
    }
    setup(&harness, &["update-ref", "refs/tags/main", "HEAD"]);
    pair(&harness, "main", "HEAD", Fallback);
    pair(&harness, "HEAD", "main", Fallback);
    fs::write(harness.cwd.join("HEAD..HEAD"), "").unwrap();
    harness.assert(&["rev-list", "--count", "HEAD..HEAD"], Fallback);
}

#[test]
fn replaced_or_missing_parents_fall_back() {
    pair(&Harness::new(Fixture::Replaced), "main", "HEAD", Fallback);
    let harness = Harness::new(Fixture::Merges);
    let parent = setup(&harness, &["rev-parse", "HEAD^"]);
    fs::remove_file(
        harness
            .cwd
            .join(".git/objects")
            .join(&parent[..2])
            .join(&parent[2..]),
    )
    .unwrap();
    pair(&harness, "HEAD", "HEAD", Fallback);
}

#[test]
fn clock_skew_in_excluded_history_forces_fallback() {
    let harness = Harness::new(Fixture::Clean);
    let mut parent = setup(&harness, &["rev-parse", "HEAD"]);
    for offset in 0..8 {
        let commit = harness
            .command("git")
            .env(
                "GIT_COMMITTER_DATE",
                format!("{} +0000", 946_684_700 + offset),
            )
            .args(["commit-tree", "HEAD^{tree}", "-p", &parent, "-m", "skew"])
            .output()
            .unwrap();
        assert!(commit.status.success(), "{commit:?}");
        parent = String::from_utf8(commit.stdout).unwrap().trim().into();
    }
    setup(&harness, &["update-ref", "refs/heads/skew", &parent]);
    harness.assert(&["rev-list", "--count", "skew..HEAD"], Fallback);
}

#[test]
fn review_worktree_ref_shadows_a_branch() {
    let harness = Harness::new(Fixture::Merges);
    let name = "main-worktree/HEAD";
    setup(&harness, &["branch", name, "HEAD^"]);
    setup(&harness, &["branch", "base", "HEAD^"]);
    for warn in ["true", "false"] {
        setup(&harness, &["config", "core.warnAmbiguousRefs", warn]);
        pair(&harness, name, "HEAD", Fallback);
        pair(&harness, name, "base", Fallback);
    }
}

#[test]
fn review_malformed_replace_ref_keeps_git_warning() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    let refs = harness.cwd.join(".git/refs/replace");
    fs::create_dir(&refs).unwrap();
    let id = setup(&harness, &["rev-parse", "base"]);
    fs::write(refs.join("a..b"), format!("{id}\n")).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
}

#[cfg(unix)]
#[test]
fn review_symlink_replace_ref_changes_history() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    let refs = harness.cwd.join(".git/refs/replace");
    fs::create_dir(&refs).unwrap();
    let id = setup(&harness, &["rev-parse", "HEAD"]);
    std::os::unix::fs::symlink("../heads/base", refs.join(id)).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
}

#[test]
fn review_commit_bytes_under_the_wrong_oid_are_left_to_git() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    let path = |name| {
        let id = setup(&harness, &["rev-parse", name]);
        harness
            .cwd
            .join(".git/objects")
            .join(&id[..2])
            .join(&id[2..])
    };
    let tip = path("HEAD");
    fs::remove_file(&tip).unwrap();
    fs::copy(path("base"), tip).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
    pair(&harness, "HEAD", "base", Fallback);
}
