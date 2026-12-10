//! The `# branch.*` lines of `status -b` against the real git: upstreams
//! the daemon must name and count in-process, and a case for every
//! condition under which it hands the call back. To cover one, add a line.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

#[path = "common/status_cases.rs"]
mod cases;
mod common;

use cases::{Case, case, config, git, run, side_branch};
use common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

/// `main` tracks `origin/main`, which is where `main` is.
fn upstream(harness: &Harness) {
    config(
        harness,
        "remote.origin.url",
        "https://example.invalid/x.git",
    );
    let fetch = "+refs/heads/*:refs/remotes/origin/*";
    config(harness, "remote.origin.fetch", fetch);
    config(harness, "branch.main.remote", "origin");
    config(harness, "branch.main.merge", "refs/heads/main");
    git(harness, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
}

/// `main` is a commit ahead of `origin/main`.
fn ahead(harness: &Harness) {
    upstream(harness);
    let commit = [
        "commit",
        "-q",
        "--allow-empty",
        "--no-gpg-sign",
        "-m",
        "ahead",
    ];
    git(harness, &commit);
}

/// `main` tracks a branch whose name is no text, as far as a file system
/// lets a ref be called so.
#[cfg(target_os = "linux")]
fn upstream_in_bytes(harness: &Harness) {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    upstream(harness);
    let run = |args: &[&[u8]]| {
        let mut git = harness.command("git");
        let done = git
            .args(args.iter().map(|arg| OsStr::from_bytes(arg)))
            .output();
        assert!(done.unwrap().status.success(), "git {args:?}");
    };
    run(&[b"config", b"branch.main.merge", b"refs/heads/topic\xff"]);
    run(&[b"update-ref", b"refs/remotes/origin/topic\xff", b"HEAD"]);
}

const BRANCHES: &[Case] = &[
    case("upstream", upstream, Native),
    #[cfg(target_os = "linux")]
    case(
        "upstream whose name is not UTF-8",
        upstream_in_bytes,
        Native,
    ),
    case("ahead of the upstream", ahead, Native),
    case(
        "upstream gone",
        |h| {
            upstream(h);
            git(h, &["update-ref", "-d", "refs/remotes/origin/main"]);
        },
        Native,
    ),
    case(
        "upstream on the remote `.`",
        |h| {
            side_branch(h);
            config(h, "branch.main.remote", ".");
            config(h, "branch.main.merge", "refs/heads/side");
        },
        Native,
    ),
    case(
        "detached",
        |h| git(h, &["checkout", "-q", "--detach"]),
        Native,
    ),
    // git names the upstream of the branch HEAD was detached from.
    case(
        "detached from a branch with an upstream",
        |h| {
            upstream(h);
            git(h, &["checkout", "-q", "--detach", "main"]);
        },
        Fallback,
    ),
    // git names the branch at the end of the chain, and its upstream.
    case(
        "HEAD through another symbolic ref",
        |h| {
            upstream(h);
            git(h, &["symbolic-ref", "refs/heads/alias", "refs/heads/main"]);
            git(h, &["symbolic-ref", "HEAD", "refs/heads/alias"]);
        },
        Native,
    ),
    case(
        "HEAD outside refs/heads",
        |h| {
            git(h, &["update-ref", "refs/other/x", "HEAD"]);
            git(h, &["symbolic-ref", "HEAD", "refs/other/x"]);
        },
        Fallback,
    ),
    case(
        "remote without merge",
        |h| config(h, "branch.main.remote", "origin"),
        Fallback,
    ),
    case(
        "two branches to merge",
        |h| {
            upstream(h);
            git(
                h,
                &["config", "--add", "branch.main.merge", "refs/heads/other"],
            );
        },
        Fallback,
    ),
    case(
        "another fetch refspec",
        |h| {
            upstream(h);
            config(
                h,
                "remote.origin.fetch",
                "+refs/heads/main:refs/remotes/origin/main",
            );
        },
        Fallback,
    ),
    case(
        "remote without a url",
        |h| {
            upstream(h);
            git(h, &["config", "--unset", "remote.origin.url"]);
        },
        Fallback,
    ),
    case(
        "ambiguous short name",
        |h| {
            upstream(h);
            git(h, &["update-ref", "refs/tags/origin/main", "HEAD"]);
        },
        Fallback,
    ),
    case(
        "upstream named HEAD",
        |h| {
            upstream(h);
            config(h, "branch.main.merge", "refs/heads/HEAD");
        },
        Fallback,
    ),
    // git reads every remote to find the upstream, and may die or warn.
    case(
        "another remote with a refspec git rejects",
        |h| {
            upstream(h);
            config(h, "remote.other.fetch", "a b");
        },
        Fallback,
    ),
    case(
        "a remote with a refspec git rejects, and no upstream",
        |h| config(h, "remote.other.push", "a b"),
        Fallback,
    ),
    case(
        "a remote url with a password git warns about",
        |h| {
            upstream(h);
            config(
                h,
                "remote.origin.url",
                "https://user:word@example.invalid/x",
            );
            config(h, "transfer.credentialsInUrl", "warn");
        },
        Fallback,
    ),
    case(
        "a second remote that is plain",
        |h| {
            upstream(h);
            config(h, "remote.other.url", "https://example.invalid/y.git");
            config(
                h,
                "remote.other.fetch",
                "+refs/heads/*:refs/remotes/other/*",
            );
            config(h, "remote.other.pushurl", "https://example.invalid/z.git");
        },
        Native,
    ),
    // History that is not what the objects say, or not plain to count.
    Case {
        fixture: Fixture::Shallow,
        ..case("shallow and ahead of the upstream", ahead, Fallback)
    },
    Case {
        fixture: Fixture::Replaced,
        ..case("replaced and ahead of the upstream", ahead, Fallback)
    },
    Case {
        fixture: Fixture::Merges,
        ..case(
            "merges between HEAD and the upstream",
            |h| {
                upstream(h);
                git(h, &["update-ref", "refs/remotes/origin/main", "HEAD~3"]);
            },
            Native,
        )
    },
    case(
        "a commit older than its parent",
        |h| {
            upstream(h);
            let mut commit = h.repo.command("git");
            let args = ["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "old"];
            let made = commit
                .env("GIT_COMMITTER_DATE", "1990-01-01T00:00:00Z")
                .args(args);
            let id = String::from_utf8(made.output().unwrap().stdout).unwrap();
            git(h, &["update-ref", "refs/heads/main", id.trim()]);
        },
        Fallback,
    ),
];

#[test]
fn branch_lines_match_git() {
    run(BRANCHES, |_| {});
}
