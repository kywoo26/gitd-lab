//! `includeIf` sections whose condition git and gix compare with different
//! values: the directory of a linked worktree, and a branch that is a
//! symbolic ref. Where only one of them reads the file, git must answer.

use std::fs;

use super::{Expect, Fallback, Fixture, Harness, Native};

const CALLS: &[&[&str]] = &[
    &["config", "--get", "user.email"],
    &["config", "--get", "core.quotePath"],
    &["status", "--porcelain=v2"],
    &["status", "-z"],
    &["log", "-1", "--format=%D"],
];

/// Each changes the output of one of `CALLS`.
const SETTINGS: &str = "[user]\nemail = included@example.invalid\n[core]\nquotePath = false\n\
    [status]\nshowUntrackedFiles = no\n";
/// Changes that of `log`, which goes to git where gix reads it.
const EXCLUDE: &str = "[log]\nexcludeDecoration = refs/heads/main\n";

fn git(h: &Harness, args: &[&str]) -> String {
    let done = h.git(args);
    assert!(done.status.success(), "git {args:?}: {done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

const LOCAL: &str = "repo/.git/config";
/// Included by `LOCAL`.
const NESTED: &str = "repo/.git/nested";
const GLOBAL: &str = "gitconfig";

/// The file a condition is in, the condition, and the routes in the main and
/// in the linked worktree. `@` is the directory of both, and the home.
#[rustfmt::skip]
const GIT_DIRS: &[(&str, &str, Expect, Expect)] = &[
    (LOCAL, "gitdir:@/repo/.git", Native, Fallback),
    (LOCAL, "gitdir:@/repo/.git/worktrees/linked", Native, Fallback),
    (LOCAL, "gitdir:@/repo/.git/worktrees/**", Native, Native),
    (LOCAL, "gitdir:@/repo/", Native, Native),
    (LOCAL, "gitdir:@/linked/", Native, Native),
    (LOCAL, "gitdir:@/", Native, Native),
    (LOCAL, "gitdir/i:@/REPO/.GIT", Native, Fallback),
    (LOCAL, "gitdir/i:@/Repo/", Native, Native),
    (LOCAL, "gitdir:./", Native, Fallback),
    (LOCAL, "gitdir:./worktrees/linked", Native, Fallback),
    (LOCAL, "gitdir:worktrees/*", Native, Fallback),
    (NESTED, "gitdir:@/repo/.git", Native, Fallback),
    (NESTED, "gitdir:./worktrees/linked", Native, Fallback),
    (NESTED, "gitdir:@/repo/", Native, Native),
    (GLOBAL, "gitdir:./repo/.git", Native, Fallback),
    (GLOBAL, "gitdir:./repo/", Native, Native),
    (GLOBAL, "gitdir:~/repo/.git", Native, Fallback),
    (GLOBAL, "gitdir:~/repo/", Native, Native),
    (GLOBAL, "gitdir:~/work/", Native, Native),
];

#[test]
fn git_dir_of_a_linked_worktree() {
    let mut h = Harness::new(Fixture::LinkedWorktree);
    let common = git(&h, &["rev-parse", "--absolute-git-dir"]);
    let root = common.strip_suffix("/repo/.git/worktrees/linked").unwrap();
    h.env.push(("HOME".into(), root.into()));
    let base = fs::read_to_string(format!("{root}/{LOCAL}")).unwrap();
    for worktree in ["repo", "linked"] {
        fs::write(format!("{root}/{worktree}/한글"), "").unwrap();
    }
    let write = |file: &str, condition: &str, included: &str| {
        fs::write(format!("{root}/extra"), included).unwrap();
        let condition = condition.replace('@', root);
        let section = format!("[includeIf \"{condition}\"]\npath = {root}/extra\n");
        let nested = format!("{base}[include]\npath = nested\n");
        for (name, text) in [(LOCAL, &*nested), (NESTED, ""), (GLOBAL, "")] {
            let section = if name == file { &*section } else { "" };
            fs::write(format!("{root}/{name}"), format!("{text}{section}")).unwrap();
        }
    };
    for &(file, condition, main, linked) in GIT_DIRS {
        write(file, condition, SETTINGS);
        for (worktree, expect) in [("repo", main), ("linked", linked)] {
            h.case.replace(format!("{condition} in {file}"));
            h.cwd = format!("{root}/{worktree}").into();
            for args in CALLS {
                h.assert(args, expect);
            }
        }
    }
    // git ignores what gix would obey, and neither finds anything in the last.
    let gitoxide = "[gitoxide \"objects\"]\nreplaceRefBase = refs/heads/\n";
    for (included, expect) in [
        (EXCLUDE, Fallback),
        (gitoxide, Fallback),
        ("# nothing\n", Native),
    ] {
        for condition in ["gitdir:@/repo/.git", "gitdir:@/repo/.git/worktrees/linked"] {
            write(LOCAL, condition, included);
            h.case.replace(format!("{condition} of {included}"));
            for args in CALLS {
                h.assert(args, expect);
            }
        }
    }
}

#[test]
fn branch_behind_symbolic_refs() {
    let h = Harness::new(Fixture::Clean);
    fs::write(h.cwd.join("new"), "").unwrap();
    fs::write(h.cwd.join(".git/extra"), SETTINGS).unwrap();
    let mut target = "refs/heads/main";
    for name in [
        "refs/other",
        "refs/heads/b2",
        "refs/heads/b3",
        "refs/heads/b4",
    ] {
        git(&h, &["symbolic-ref", name, target]);
        target = name;
    }
    // git gives up at five refs, `HEAD` being the first.
    for (head, condition, expect) in [
        ("refs/heads/main", "main", Native),
        ("refs/heads/main", "b2", Native),
        ("refs/heads/unborn", "unborn", Native),
        ("refs/other", "main", Fallback),
        ("refs/other", "other", Native),
        ("refs/heads/b2", "main", Fallback),
        ("refs/heads/b2", "b2", Fallback),
        ("refs/heads/b2", "*", Native),
        ("refs/heads/b2", "work/", Native),
        ("refs/heads/b3", "main", Fallback),
        ("refs/heads/b4", "main", Native),
        ("refs/heads/b4", "b4", Fallback),
    ] {
        git(&h, &["symbolic-ref", "HEAD", head]);
        let key = format!("includeIf.onbranch:{condition}.path");
        git(&h, &["config", &key, "extra"]);
        h.case.replace(format!("{head} onbranch:{condition}"));
        h.assert(&["config", "--get", "user.email"], expect);
        // Without a commit it is git's anyway.
        let commit = h.git(&["rev-parse", "--quiet", "--verify", "HEAD"]);
        if commit.status.success() {
            h.assert(&["status", "-z"], expect);
        }
        git(&h, &["config", "--unset", &key]);
    }
}
