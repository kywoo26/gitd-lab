//! `includeIf` sections that git and gix may judge by different values. Where
//! only one of them reads the file, and for a condition gitd does not judge,
//! git must answer.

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

/// The harness in `linked`, and the directory it and `repo` are in.
fn linked_worktree() -> (Harness, String) {
    let h = Harness::new(Fixture::LinkedWorktree);
    let git_dir = git(&h, &["rev-parse", "--absolute-git-dir"]);
    let root = git_dir.strip_suffix("/repo/.git/worktrees/linked").unwrap();
    (h, root.to_owned())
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
    (LOCAL, "gitdir:worktrees/*", Native, Fallback),
    (LOCAL, "gitdir:./", Fallback, Fallback),
    (LOCAL, "gitdir/i:worktrees/[L]inked", Fallback, Fallback),
    (LOCAL, "gitdir/i:worktrees/[!L]inked", Fallback, Fallback),
    (LOCAL, "gitdir:~root/", Fallback, Fallback),
    (NESTED, "gitdir:@/repo/.git", Native, Fallback),
    (NESTED, "gitdir:@/repo/", Native, Native),
    (GLOBAL, "gitdir:./repo/", Fallback, Fallback),
    (GLOBAL, "gitdir:~/repo/.git", Native, Fallback),
    (GLOBAL, "gitdir:~/repo/", Native, Native),
    (GLOBAL, "gitdir:~/work/", Native, Native),
];

#[test]
fn git_dir_of_a_linked_worktree() {
    let (mut h, root) = linked_worktree();
    let root = &*root;
    h.env.push(("HOME".into(), root.into()));
    let base = fs::read_to_string(format!("{root}/{LOCAL}")).unwrap();
    for worktree in ["repo", "linked"] {
        fs::write(format!("{root}/{worktree}/한글"), "").unwrap();
    }
    let write = |file: &str, condition: &str, included: &[u8]| {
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
        write(file, condition, SETTINGS.as_bytes());
        for (worktree, expect) in [("repo", main), ("linked", linked)] {
            h.case.replace(format!("{condition} in {file}"));
            h.cwd = format!("{root}/{worktree}").into();
            for args in CALLS {
                h.assert(args, expect);
            }
        }
    }
    // Files that only gix reads, then files that only git reads. git ignores
    // what gix would obey, dies on the last two, and gix takes `FF FE` for a
    // byte order mark.
    let gitoxide = b"[gitoxide \"objects\"]\nreplaceRefBase = refs/heads/\n";
    for (included, only_gix, only_git) in [
        (EXCLUDE.as_bytes(), Fallback, Fallback),
        (gitoxide, Fallback, Fallback),
        (b"# nothing\n", Native, Native),
        (b"[broken\n", Fallback, Fallback),
        (b"\xff\xfe", Native, Fallback),
    ] {
        for (condition, expect) in [
            ("gitdir:@/repo/.git", only_gix),
            ("gitdir:@/repo/.git/worktrees/linked", only_git),
        ] {
            write(LOCAL, condition, included);
            h.case.replace(format!("{condition} of {included:?}"));
            for args in CALLS {
                h.assert(args, expect);
            }
        }
    }
}

/// A section without a `path` includes nothing, whatever its condition, and
/// one with two is read in another order by gix.
#[test]
fn sections_with_no_path_or_two() {
    let (h, root) = linked_worktree();
    fs::write(h.cwd.join("new"), "").unwrap();
    for show in ["no", "all"] {
        let text = format!("[status]\nshowUntrackedFiles = {show}\n");
        fs::write(format!("{root}/{show}"), text).unwrap();
    }
    let remote = "hasconfig:remote.*.url:https://example.invalid/**";
    let holds = "gitdir:repo/";
    for (condition, body, expect) in [
        (remote, "# Work identity", Native),
        (remote, "path = no", Fallback),
        (holds, "path = no", Native),
        (holds, "path = no\npath = all", Fallback),
        (holds, "path = all\npath = no", Fallback),
    ] {
        let text = format!("[user]\nemail = t@example\n[includeIf \"{condition}\"]\n{body}\n");
        fs::write(format!("{root}/{GLOBAL}"), &text).unwrap();
        h.case.replace(text);
        for args in CALLS.iter().chain([&&["rev-parse", "HEAD"][..]]) {
            h.assert(args, expect);
        }
    }
}

/// git also matches the name `PWD` gives the git dir, but only from the top
/// of the work tree or from the git dir. `clients/pwd-cases.json` is for both
/// clients: the condition of an `includeIf`, the caller's directory in `@`
/// (`work` leads back to it) and `PWD`, whether the request has that `PWD`,
/// and what the daemon then does.
#[cfg(unix)]
#[test]
fn git_dir_by_the_name_of_the_caller() {
    let (mut h, root) = linked_worktree();
    std::os::unix::fs::symlink(".", format!("{root}/work")).unwrap();
    fs::create_dir(format!("{root}/repo/sub")).unwrap();
    fs::write(format!("{root}/extra"), SETTINGS).unwrap();
    let cases = include_str!("../../../../clients/pwd-cases.json");
    let mut cases: Vec<(String, String, String, bool, String)> =
        serde_json::from_str(cases).unwrap();
    // The system still takes this path to `work/repo`, but not `/.git` in it.
    let mut long = cases[5].clone();
    long.2 = format!("{:/<4092}", long.2.replace('@', &root));
    cases.push(long);
    for (condition, cwd, pwd, sent, route) in cases {
        let [condition, pwd] = [condition, pwd].map(|text| text.replace('@', &root));
        h.case.replace(format!("{condition} in {cwd}"));
        h.cwd = format!("{root}/{cwd}").into();
        h.env = vec![("PWD".into(), pwd.clone())];
        let request: serde_json::Value = serde_json::from_str(&h.request(&[]).to_line()).unwrap();
        let expected = sent.then(|| pwd.clone().into());
        assert_eq!(request["env"].get("PWD"), expected.as_ref(), "{pwd}");
        let section = format!("[includeIf \"{condition}\"]\npath = extra\n");
        fs::write(format!("{root}/{GLOBAL}"), section).unwrap();
        let expect = if route == "native" { Native } else { Fallback };
        for args in CALLS {
            h.assert(args, expect);
        }
    }
}

/// git dies on a directory it includes by such a name, and gix, which takes
/// `~//` for the home too, passes over it. A client that does not send `PWD`
/// must not get another answer.
#[cfg(unix)]
#[test]
fn directory_included_by_the_name_of_the_caller() {
    let (mut h, root) = linked_worktree();
    fs::create_dir(format!("{root}/repo/sub")).unwrap();
    std::os::unix::fs::symlink("repo", format!("{root}/alias")).unwrap();
    let section = |name| format!("[includeIf \"gitdir:{name}/\"]\npath = repo\n");
    for (cwd, pwd, text) in [
        ("repo", &*format!("{root}//repo"), section("~/")),
        ("repo/sub", "../alias", section("~/") + &section("alias")),
    ] {
        fs::write(format!("{root}/{GLOBAL}"), text).unwrap();
        h.cwd = format!("{root}/{cwd}").into();
        h.env = vec![("HOME".into(), root.clone()), ("PWD".into(), pwd.into())];
        h.assert(&["status", "-z"], Fallback);
        assert_eq!(h.git(&["status", "-z"]).status.code(), Some(128));
        let mut request = h.request(&["rev-parse", "HEAD"]);
        request.env.as_mut().unwrap().remove("PWD").unwrap();
        assert_eq!(h.exchange(h.connect(), &request).stdout, b"", "{pwd}");
    }
}

#[test]
fn branch_behind_symbolic_refs() {
    let h = Harness::new(Fixture::Clean);
    fs::write(h.cwd.join("new"), "").unwrap();
    fs::write(h.cwd.join(".git/extra"), SETTINGS).unwrap();
    git(&h, &["branch", "feature/one"]);
    git(&h, &["tag", "v1"]);
    for (name, target) in [
        ("refs/other", "refs/heads/main"),
        ("refs/heads/b2", "refs/other"),
        ("refs/heads/b1", "refs/heads/feature/one"),
        ("refs/heads/tag", "refs/tags/v1"),
    ] {
        git(&h, &["symbolic-ref", name, target]);
    }
    let id = git(&h, &["rev-parse", "HEAD"]);
    // Only a branch that `HEAD` names itself is judged here.
    for (head, condition, expect) in [
        ("refs/heads/feature/one", "*", Native),
        ("refs/heads/feature/one", "feature/", Native),
        ("refs/heads/feature/one", "**/one", Native),
        ("refs/heads/b1", "*", Fallback),
        ("refs/heads/b1", "feature/", Fallback),
        ("refs/heads/tag", "**", Fallback),
        (&id, "**", Native),
        ("refs/heads/main", "main", Native),
        ("refs/heads/main", "b2", Native),
        ("refs/heads/unborn", "unborn", Native),
        ("refs/other", "main", Fallback),
        ("refs/other", "other", Fallback),
        ("refs/heads/b2", "main", Fallback),
        ("refs/heads/b2", "b2", Fallback),
    ] {
        let link = if head == id { "" } else { "ref: " };
        fs::write(h.cwd.join(".git/HEAD"), format!("{link}{head}\n")).unwrap();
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
