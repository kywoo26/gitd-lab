//! Linked worktree refs that differ from a lookup candidate only in case.

use std::fs;

use super::{Expect, Fallback, Fixture, Harness, Native, git_ok};

// Probe the actual loose file. core.ignoreCase cannot make a case-sensitive
// file system open both spellings. Windows CI must exercise the alias path.
fn case_route(h: &Harness, stored: &str, candidate: &str) -> Expect {
    let common = h.repo.path().parent().unwrap().join("repo/.git");
    let contents = fs::read(common.join(stored)).unwrap();
    let other = common.join(candidate);
    let alias = other.try_exists().unwrap();
    #[cfg(windows)]
    if std::env::var_os("CI").is_some() {
        assert!(alias, "Windows CI must open {stored} as {candidate}");
    }
    h.case
        .replace(format!("{stored} as {candidate}, alias={alias}"));
    if alias {
        assert_eq!(fs::read(other).unwrap(), contents);
        Fallback
    } else {
        Native
    }
}

#[test]
fn head_case_alias() {
    let h = Harness::new(Fixture::LinkedWorktree);
    let args = [
        "for-each-ref",
        "--format=%(refname)%00%(HEAD)",
        "refs/heads",
    ];
    git_ok(&h, &["symbolic-ref", "HEAD", "refs/heads/Linked"]);
    h.assert(
        &args,
        case_route(&h, "refs/heads/linked", "refs/heads/Linked"),
    );
    git_ok(&h, &["symbolic-ref", "HEAD", "refs/heads/linked"]);
    h.assert(&args, Native);
}

#[test]
fn private_ref_case_alias() {
    let h = Harness::new(Fixture::LinkedWorktree);
    let args = [
        "for-each-ref",
        "--format=%(refname:short)",
        "refs/heads/worktree/Topic",
    ];
    git_ok(&h, &["branch", "worktree/Topic"]);
    git_ok(&h, &["update-ref", "refs/worktree/topic", "HEAD"]);
    h.assert(
        &args,
        case_route(
            &h,
            "worktrees/linked/refs/worktree/topic",
            "worktrees/linked/refs/worktree/Topic",
        ),
    );
    git_ok(&h, &["update-ref", "-d", "refs/worktree/topic"]);
    h.assert(&args, Native);
}

// Git tries additional prefixes and a remote HEAD even for a fully
// qualified local upstream. Request only metadata to isolate that check.
fn local_upstream(stored: &str, candidate: &str) {
    let h = Harness::new(Fixture::LinkedWorktree);
    let args = [
        "for-each-ref",
        "--format=%(upstream:remoteref)",
        "refs/heads/linked",
    ];
    git_ok(&h, &["config", "branch.linked.remote", "."]);
    git_ok(&h, &["config", "branch.linked.merge", "refs/heads/main"]);
    git_ok(&h, &["update-ref", stored, "HEAD"]);
    h.assert(&args, case_route(&h, stored, candidate));
    git_ok(&h, &["update-ref", "-d", stored]);
    h.assert(&args, Native);
}

#[test]
fn upstream_candidate_case_alias() {
    local_upstream("refs/tags/refs/heads/Main", "refs/tags/refs/heads/main");
}

#[test]
fn upstream_remote_head_case_alias() {
    local_upstream(
        "refs/remotes/refs/heads/main/head",
        "refs/remotes/refs/heads/main/HEAD",
    );
}
