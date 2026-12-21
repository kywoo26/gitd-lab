//! 단일 log와 diff에서 작업 트리 전용 표기와 로컬 브랜치가 겹치는 경우.

use std::{fs, io};

use super::{Expect, Fixture, Harness, git};

#[test]
fn main_worktree() -> io::Result<()> {
    check(Fixture::Clean)
}

#[test]
fn linked_worktree() -> io::Result<()> {
    check(Fixture::LinkedWorktree)
}

fn check(fixture: Fixture) -> io::Result<()> {
    let h = Harness::new(fixture);
    let parent = git(&h, &["rev-parse", "HEAD"]);
    fs::write(h.cwd.join("b"), "b\n")?;
    git(&h, &["add", "b"]);
    git(&h, &["commit", "-m", "add b"]);
    let tip = git(&h, &["rev-parse", "HEAD"]);
    let main = git(&h, &["rev-parse", "main"]);
    git(&h, &["branch", "main-worktree/HEAD", &main]);
    for branch in ["topic", "main-worktree/topic", "worktrees/linked/HEAD"] {
        git(&h, &["branch", branch]);
    }
    git(&h, &["branch", "-m", "main-worktree/ORIG_HEAD"]);
    git(&h, &["-C", "../repo", "update-ref", "ORIG_HEAD", &parent]);

    // ORIG_HEAD는 동명 브랜치와 커밋이 다르고, 주 작업 트리의 HEAD는 같다.
    for (name, id, paths) in [
        ("main-worktree/ORIG_HEAD", &parent, "b\n"),
        (
            "main-worktree/HEAD",
            &main,
            if main == tip { "" } else { "b\n" },
        ),
    ] {
        let warning = format!("warning: refname '{name}' is ambiguous.\n");
        for (args, stdout) in [
            (
                &["log", "-1", "--format=%H", name, "--"][..],
                format!("{id}\n"),
            ),
            (&["diff", "--name-only", name], paths.to_owned()),
        ] {
            let output = h.git(args);
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            assert_eq!(output.stdout, stdout.as_bytes(), "{args:?}");
            assert_eq!(output.stderr, warning.as_bytes(), "{args:?}");
            h.assert_route(args, Expect::Fallback, Some(output));
        }
    }
    for (name, route) in [
        ("worktrees/linked/HEAD", Expect::Fallback),
        ("main-worktree/topic", Expect::Fallback),
        ("refs/heads/main-worktree/ORIG_HEAD", Expect::Native),
        ("refs/heads/worktrees/linked/HEAD", Expect::Native),
        ("topic", Expect::Native),
        ("HEAD", Expect::Native),
    ] {
        h.assert(&["log", "-1", "--format=%H", name, "--"], route);
        h.assert(&["diff", "--name-only", name], route);
    }
    Ok(())
}

#[test]
fn broken_main_orig_head() -> io::Result<()> {
    let h = Harness::new(Fixture::LinkedWorktree);
    let name = "main-worktree/ORIG_HEAD";
    git(&h, &["branch", "-m", name]);
    fs::write(h.cwd.join("../repo/.git/ORIG_HEAD"), "garbage\n")?;
    check_ignored_ref(&h, name, "broken ref");
    Ok(())
}

#[test]
fn unborn_main_head() {
    let h = Harness::new(Fixture::LinkedWorktree);
    let name = "main-worktree/HEAD";
    git(&h, &["branch", name]);
    git(
        &h,
        &["-C", "../repo", "symbolic-ref", "HEAD", "refs/heads/unborn"],
    );
    check_ignored_ref(&h, name, "dangling symref");
}

fn check_ignored_ref(h: &Harness, name: &str, reason: &str) {
    let warning = format!("warning: ignoring {reason} {name}\n");
    let tip = git(h, &["rev-parse", "HEAD"]) + "\n";
    for (args, stdout) in [
        (&["log", "-1", "--format=%H", name, "--"][..], tip.as_str()),
        (&["diff", "--name-only", name, "--"], ""),
        (&["diff", "--name-only", name], ""),
    ] {
        let output = h.git(args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(output.stdout, stdout.as_bytes(), "{args:?}");
        assert_eq!(output.stderr, warning.as_bytes(), "{args:?}");
        h.assert_route(args, Expect::Fallback, Some(output));
    }
}
