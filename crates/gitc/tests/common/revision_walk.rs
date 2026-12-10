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

fn loose_object(harness: &Harness, rev: &str) -> std::path::PathBuf {
    let id = setup(harness, &["rev-parse", rev]);
    harness
        .cwd
        .join(".git/objects")
        .join(&id[..2])
        .join(&id[2..])
}

fn pair(harness: &Harness, left: &str, right: &str, expect: Expect) {
    let range = format!("{left}..{right}");
    harness.assert(&[ANCESTOR[0], ANCESTOR[1], left, right], expect);
    harness.assert(&["rev-list", "--count", &range], expect);
    harness.assert(&["rev-list", &range, "--count"], expect);
}

#[test]
fn supported_history_is_native_in_both_directions() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    pair(&harness, "base", "HEAD", Native);
    pair(&harness, "HEAD", "base", Native);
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
    let tip = loose_object(&harness, "HEAD");
    fs::remove_file(&tip).unwrap();
    fs::copy(loose_object(&harness, "base"), tip).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
    pair(&harness, "HEAD", "base", Fallback);
}

#[test]
fn review_loose_commit_must_end_at_the_end_of_its_zlib_stream() {
    let harness = Harness::new(Fixture::Clean);
    setup(&harness, &["branch", "base", "HEAD"]);
    for message in ["middle", "tip"] {
        setup(&harness, &["commit", "--allow-empty", "-m", message]);
    }
    for rev in ["HEAD", "HEAD^"] {
        let path = loose_object(&harness, rev);
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let with_garbage = [original.as_slice(), b"extra"].concat();
        for contents in [with_garbage.as_slice(), &original[..original.len() - 3]] {
            fs::write(&path, contents).unwrap();
            pair(&harness, "base", "HEAD", Fallback);
        }
        fs::write(path, original).unwrap();
    }
    pair(&harness, "base", "HEAD", Native);
}
