//! Which commands take which spelling of a revision. A spelling is one row
//! here, whatever parses or resolves it.

use super::{Expect, Expect::Fallback, Expect::Native, Fixture, Harness, git};

/// The commands that take the same spellings so far.
const HEAD_ONLY: &[&[&str]] = &[
    &["rev-parse", "{}"],
    &["ls-tree", "-r", "--name-only", "-z", "{}", "--"],
];
const HEAD_OR_ID: &[&[&str]] = &[
    &["cat-file", "-e", "{}:tracked.txt"],
    &["show", "{}:tracked.txt"],
    &["cat-file", "-e", "{}^{commit}"],
];
const LOCAL: &[&[&str]] = &[
    &["log", "-1", "--format=%H", "{}", "--"],
    &["diff", "--name-status", "{}", "--"],
];
const ENDPOINT: &[&[&str]] = &[
    &["log", "--format=%H", "{}..main", "--"],
    &["rev-list", "--count", "main..{}"],
    &["merge-base", "--is-ancestor", "{}", "main"],
];

#[test]
fn every_command_takes_the_same_spellings_loose_and_packed() {
    let h = Harness::new(Fixture::Clean);
    git(&h, &["commit", "--allow-empty", "-m", "second"]);
    let id = git(&h, &["rev-parse", "HEAD"]);
    let short = git(&h, &["rev-parse", "--short=10", "HEAD"]);
    let main = "refs/remotes/origin/main";
    // Longer than an ID, so git does not take it for an abbreviated one.
    let long_hex = "a".repeat(41);
    let full_hex = format!("refs/heads/{long_hex}");
    for args in [
        &["branch", "feat.x"][..],
        &["branch", "team/-topic"],
        &["branch", &long_hex],
        &["tag", "light"],
        &["tag", "-a", "annotated", "-m", "tag"],
        &["update-ref", main, "HEAD^"],
        &["config", "remote.origin.url", "nowhere"],
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
        &["branch", "--set-upstream-to=origin/main", "main"],
    ] {
        git(&h, args);
    }
    for packed in [false, true] {
        if packed {
            git(&h, &["pack-refs", "--all"]);
        }
        h.case.replace(format!("packed {packed}"));
        for (rev, routes) in [
            ("HEAD", [Native; 4]),
            (&id, [Fallback, Native, Native, Native]),
            ("main", [Fallback, Fallback, Native, Native]),
            ("refs/heads/main", [Fallback, Fallback, Native, Native]),
            // The branch refs/heads/heads/main would be the local one.
            ("heads/main", [Fallback, Fallback, Fallback, Native]),
            ("feat.x", [Fallback, Fallback, Fallback, Native]),
            ("team/-topic", [Fallback, Fallback, Native, Fallback]),
            (&long_hex, [Fallback, Fallback, Fallback, Native]),
            (&full_hex, [Fallback, Fallback, Native, Native]),
            ("light", [Fallback, Fallback, Fallback, Native]),
            ("origin/main", [Fallback, Fallback, Fallback, Native]),
            ("annotated", [Fallback; 4]),
            (&short, [Fallback; 4]),
            ("HEAD~1", [Fallback; 4]),
            ("HEAD^", [Fallback; 4]),
            ("@{u}", [Fallback; 4]),
        ] {
            for (commands, route) in [HEAD_ONLY, HEAD_OR_ID, LOCAL, ENDPOINT].iter().zip(routes) {
                for command in *commands {
                    let args: Vec<_> = command.iter().map(|arg| arg.replace("{}", rev)).collect();
                    let args: Vec<_> = args.iter().map(String::as_str).collect();
                    h.assert(&args, route);
                }
            }
        }
    }
}

/// `rev-parse` and `diff` leave a HEAD that takes more than one step to git.
#[test]
fn a_symbolic_ref_behind_head() {
    let h = Harness::new(Fixture::Clean);
    git(&h, &["symbolic-ref", "refs/heads/alias", "refs/heads/main"]);
    let check = |direct: Expect| {
        h.assert(&["rev-parse", "HEAD"], direct);
        h.assert(&["diff", "--name-only", "HEAD", "--"], direct);
        h.assert(&["log", "-1", "--format=%H"], Native);
        h.assert(&["log", "-1", "--format=%H", "HEAD", "--"], Native);
        h.assert(&["status", "-z"], Native);
        h.assert(&["cat-file", "-e", "HEAD:tracked.txt"], Native);
        h.assert(&["rev-list", "--count", "HEAD..main"], Native);
    };
    check(Native);
    for target in ["refs/heads/alias", "refs/remotes/origin/main"] {
        h.case.replace(target.into());
        git(&h, &["update-ref", "refs/remotes/origin/main", "main"]);
        git(&h, &["symbolic-ref", "HEAD", target]);
        check(Fallback);
    }
}

/// Git takes any white space after the ID. A branch by name is only read as
/// git writes it.
#[test]
fn a_branch_file_that_ends_in_crlf() {
    let h = Harness::new(Fixture::Clean);
    let id = git(&h, &["rev-parse", "HEAD"]);
    std::fs::write(h.cwd.join(".git/refs/heads/main"), format!("{id}\r\n")).unwrap();
    for (rev, single) in [("HEAD", Native), ("main", Fallback)] {
        h.assert(&["log", "-1", "--format=%H", rev, "--"], single);
        h.assert(&["diff", "--name-only", rev, "--"], single);
        h.assert(&["rev-list", "--count", &format!("{rev}..{id}")], Native);
    }
    h.assert(&["rev-parse", "HEAD"], Native);
}
